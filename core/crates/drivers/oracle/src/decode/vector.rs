use oracledb::{Vector, VectorData};
use tablepro_core::Value;

// As the literal TO_VECTOR takes.
pub(super) fn value(vector: &Vector) -> Value {
    Value::Text(text(vector))
}

pub(super) fn text(vector: &Vector) -> String {
    match vector {
        Vector::Dense(data) => format!("[{}]", numbers(data)),
        Vector::Sparse(sparse) => {
            // The literal counts dimensions from 1.
            let indices: Vec<String> = sparse.indices().iter().map(|index| (index + 1).to_string()).collect();
            format!(
                "[{},[{}],[{}]]",
                sparse.num_dimensions(),
                indices.join(","),
                numbers(sparse.values())
            )
        }
    }
}

fn numbers(data: &VectorData) -> String {
    fn join<T: ToString>(values: &[T]) -> String {
        values.iter().map(ToString::to_string).collect::<Vec<_>>().join(",")
    }
    match data {
        VectorData::Float32(values) => join(values),
        VectorData::Float64(values) => join(values),
        VectorData::Int8(values) => join(values),
        VectorData::Binary(values) => join(values),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vector_reads_as_its_literal() {
        let dense = Vector::Dense(VectorData::Float32(vec![1.5, 2.0, -0.25]));

        assert_eq!(text(&dense), "[1.5,2,-0.25]");
    }
}
