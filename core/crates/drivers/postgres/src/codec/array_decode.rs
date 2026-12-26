use fallible_iterator::FallibleIterator;
use postgres_protocol::types::{ArrayDimension, array_from_sql};
use postgres_types::Type;
use tablepro_core::Value;

use super::array_text::{array_text, element_text};
use super::decode::{decode_binary, other, undecodable};
use super::{WireError, oid};

/// Deeper than PostgreSQL allows (MAXDIM is 6), so a hostile header
/// cannot drive the nesting.
const MAX_DIMENSIONS: usize = 6;

/// An array as nested `Value::Array`s, one level per dimension.
///
/// `Value::Array` has nowhere to keep a lower bound, so an array that
/// does not start at 1 is kept as the server's text instead, bounds
/// included, rather than silently renumbered. An int2vector or oidvector
/// starts at 0 and has a text form of its own, its numbers with spaces
/// between them.
pub(crate) fn decode_array(ty: &Type, element: &Type, raw: &[u8]) -> Result<Value, WireError> {
    let array = array_from_sql(raw).map_err(|_| WireError::Malformed)?;
    if matches!(ty.oid(), oid::INT2_VECTOR | oid::OID_VECTOR) {
        let mut numbers = array.values();
        let mut texts = Vec::new();
        while let Some(number) = numbers.next().map_err(|_| WireError::Malformed)? {
            let number = decode_binary(element, number.ok_or(WireError::Malformed)?);
            texts.push(element_text(&number).map_err(|_| WireError::Malformed)?);
        }
        return Ok(other(ty, texts.join(" ")));
    }
    let dimensions: Vec<ArrayDimension> = array.dimensions().collect().map_err(|_| WireError::Malformed)?;
    if dimensions.is_empty() {
        return Ok(Value::Array(Vec::new()));
    }
    if dimensions.len() > MAX_DIMENSIONS {
        return Err(WireError::Malformed);
    }
    // The server sends an empty array with no dimensions, so a dimension
    // of length 0 beside others could only make `nest` build the others'
    // empty arrays from a few bytes.
    let lengths: Vec<usize> = dimensions
        .iter()
        .map(|dimension| match usize::try_from(dimension.len) {
            Ok(0) | Err(_) => Err(WireError::Malformed),
            Ok(length) => Ok(length),
        })
        .collect::<Result<_, _>>()?;
    let total = lengths
        .iter()
        .try_fold(1usize, |total, length| total.checked_mul(*length))
        .ok_or(WireError::Malformed)?;
    // Not `collect`, which would reserve room for the header's count
    // before reading an element: the cell's bytes bound the allocation.
    let mut elements = array.values();
    let mut values = Vec::new();
    while let Some(value) = elements.next().map_err(|_| WireError::Malformed)? {
        values.push(match value {
            Some(bytes) => decode_binary(element, bytes),
            None => Value::Null,
        });
    }
    if values.len() != total {
        return Err(WireError::Malformed);
    }
    let nested = nest(&lengths, &mut values.into_iter());
    if dimensions.iter().all(|dimension| dimension.lower_bound == 1) {
        return Ok(Value::Array(nested));
    }
    let bounds: String = dimensions
        .iter()
        .map(|dimension| {
            let upper = i64::from(dimension.lower_bound) + i64::from(dimension.len) - 1;
            format!("[{}:{upper}]", dimension.lower_bound)
        })
        .collect();
    Ok(match array_text(&nested, ty.name()) {
        Ok(text) => other(ty, format!("{bounds}={text}")),
        Err(reason) => undecodable(ty, reason),
    })
}

fn nest(lengths: &[usize], values: &mut impl Iterator<Item = Value>) -> Vec<Value> {
    match lengths.split_first() {
        Some((length, [])) => values.take(*length).collect(),
        Some((length, inner)) => (0..*length).map(|_| Value::Array(nest(inner, values))).collect(),
        None => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use bytes::BytesMut;
    use postgres_protocol::IsNull;
    use postgres_protocol::types::{ArrayDimension, array_to_sql, int4_to_sql, text_to_sql};

    use super::*;

    fn int4_array(dimensions: Vec<ArrayDimension>, values: &[Option<i32>]) -> BytesMut {
        let mut out = BytesMut::new();
        array_to_sql(
            dimensions,
            Type::INT4.oid(),
            values.iter().copied(),
            |value, out| match value {
                Some(value) => {
                    int4_to_sql(value, out);
                    Ok(IsNull::No)
                }
                None => Ok(IsNull::Yes),
            },
            &mut out,
        )
        .expect("an array");
        out
    }

    #[test]
    fn a_declared_count_the_bytes_cannot_hold_is_malformed() {
        let raw = int4_array(
            vec![ArrayDimension {
                len: i32::MAX,
                lower_bound: 1,
            }],
            &[],
        );

        assert_eq!(
            decode_array(&Type::INT4_ARRAY, &Type::INT4, &raw),
            Err(WireError::Malformed)
        );
    }

    #[test]
    fn a_dimension_of_length_zero_is_malformed() {
        let raw = int4_array(
            vec![
                ArrayDimension {
                    len: i32::MAX,
                    lower_bound: 1,
                },
                ArrayDimension { len: 0, lower_bound: 1 },
            ],
            &[],
        );

        assert_eq!(
            decode_array(&Type::INT4_ARRAY, &Type::INT4, &raw),
            Err(WireError::Malformed)
        );
    }

    #[test]
    fn a_two_dimensional_array_nests_by_dimension() {
        let dimensions = vec![
            ArrayDimension { len: 2, lower_bound: 1 },
            ArrayDimension { len: 2, lower_bound: 1 },
        ];
        let raw = int4_array(dimensions, &[Some(1), Some(2), None, Some(4)]);

        let value = decode_array(&Type::INT4_ARRAY, &Type::INT4, &raw).expect("an array");

        assert_eq!(
            value,
            Value::Array(vec![
                Value::Array(vec![Value::Int(1), Value::Int(2)]),
                Value::Array(vec![Value::Null, Value::Int(4)]),
            ])
        );
    }

    #[test]
    fn array_lower_bound_2_is_other_text() {
        let raw = int4_array(vec![ArrayDimension { len: 2, lower_bound: 2 }], &[Some(7), None]);

        let value = decode_array(&Type::INT4_ARRAY, &Type::INT4, &raw).expect("an array");

        let Value::Other(other) = value else {
            panic!("a renumbered array was not kept as text: {value:?}");
        };
        assert_eq!(other.text, "[2:3]={7,NULL}");
        assert_eq!(other.type_name, "_int4");
    }

    #[test]
    fn an_empty_array_has_no_dimensions() {
        let raw = int4_array(Vec::new(), &[]);

        assert_eq!(
            decode_array(&Type::INT4_ARRAY, &Type::INT4, &raw),
            Ok(Value::Array(Vec::new()))
        );
    }

    #[test]
    fn text_elements_are_quoted_where_the_text_form_needs_it() {
        let mut raw = BytesMut::new();
        array_to_sql(
            vec![ArrayDimension { len: 2, lower_bound: 0 }],
            Type::TEXT.oid(),
            ["a b", "NULL"],
            |value, out| {
                text_to_sql(value, out);
                Ok(IsNull::No)
            },
            &mut raw,
        )
        .expect("an array");

        let Ok(Value::Other(other)) = decode_array(&Type::TEXT_ARRAY, &Type::TEXT, &raw) else {
            panic!("a renumbered array was not kept as text");
        };
        assert_eq!(other.text, "[0:1]={\"a b\",\"NULL\"}");
    }

    #[test]
    fn a_renumbered_array_of_bytes_keeps_input_the_server_reads() {
        let mut raw = BytesMut::new();
        array_to_sql(
            vec![ArrayDimension { len: 1, lower_bound: 2 }],
            Type::BYTEA.oid(),
            [&[0xabu8][..]],
            |value, out| {
                out.extend_from_slice(value);
                Ok(IsNull::No)
            },
            &mut raw,
        )
        .expect("an array");

        let Ok(Value::Other(other)) = decode_array(&Type::BYTEA_ARRAY, &Type::BYTEA, &raw) else {
            panic!("a renumbered array was not kept as text");
        };
        assert_eq!(other.text, r#"[2:2]={"\\xab"}"#);
    }

    #[test]
    fn a_vector_prints_its_numbers_with_spaces() {
        let vector = |values: &[i16]| {
            let mut raw = BytesMut::new();
            array_to_sql(
                vec![ArrayDimension {
                    len: i32::try_from(values.len()).expect("a length"),
                    lower_bound: 0,
                }],
                Type::INT2.oid(),
                values.iter().copied(),
                |value, out| {
                    out.extend_from_slice(&value.to_be_bytes());
                    Ok(IsNull::No)
                },
                &mut raw,
            )
            .expect("a vector");
            match decode_array(&Type::INT2_VECTOR, &Type::INT2, &raw) {
                Ok(Value::Other(other)) => other.text,
                unread => panic!("a vector was not kept as text: {unread:?}"),
            }
        };

        assert_eq!(vector(&[1, 2]), "1 2");
        assert_eq!(vector(&[]), "");
    }
}
