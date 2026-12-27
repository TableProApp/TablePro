use super::*;

// What a server answers, with its half of a key exchange when it has one.
pub(crate) fn answer(cipher: u8, checksum: u8, exchange: Option<[&[u8]; 4]>) -> Vec<u8> {
    let version = VERSION.to_be_bytes();
    let mut integrity: Vec<(u16, &[u8])> = vec![(VERSION_FIELD, &version)];
    let checksum = [checksum];
    integrity.push((UB1, &checksum));
    let bits = exchange.map(|[_, prime, ..]| u16::try_from(prime.len() * 8).unwrap().to_be_bytes());
    if let (Some(bits), Some(exchange)) = (&bits, exchange) {
        integrity.extend([(UB2, bits.as_slice()), (UB2, bits.as_slice())]);
        integrity.extend(exchange.map(|value| (BYTES, value)));
    }
    message(&[
        service(
            SUPERVISOR,
            &[(VERSION_FIELD, &version), (STATUS, &[0, 31]), (BYTES, &[1, 2])],
        ),
        service(AUTHENTICATION, &[(VERSION_FIELD, &version), (STATUS, &[0xFB, 0xFF])]),
        service(ENCRYPTION, &[(VERSION_FIELD, &version), (UB1, &[cipher])]),
        service(INTEGRITY, &integrity),
    ])
}

fn offered(level: OracleEncryption) -> (Vec<u8>, Vec<u8>) {
    let request = request(level);
    let mut fields = Fields(&request);
    assert_eq!(fields.u32(), Ok(MAGIC));
    assert_eq!(usize::from(fields.u16().unwrap()), request.len());
    fields.take(4).unwrap();
    let services = fields.u16().unwrap();
    fields.take(1).unwrap();
    let mut lists = Vec::new();
    for _ in 0..services {
        let (kind, count) = (fields.u16().unwrap(), fields.u16().unwrap());
        fields.take(4).unwrap();
        let values: Vec<_> = (0..count).map(|_| fields.field().unwrap()).collect();
        if [ENCRYPTION, INTEGRITY].contains(&kind) {
            lists.push(values[1].1.to_vec());
        }
    }
    assert!(fields.0.is_empty());
    let checksums = lists.pop().unwrap();
    (lists.pop().unwrap(), checksums)
}

#[test]
fn where_none_sits_in_the_lists_says_the_level() {
    assert_eq!(offered(OracleEncryption::Rejected), (vec![0], vec![0]));
    assert_eq!(
        offered(OracleEncryption::Accepted),
        (vec![0, 17, 16, 15], vec![0, 4, 6, 5, 3, 1])
    );
    assert_eq!(
        offered(OracleEncryption::Requested),
        (vec![17, 16, 15, 0], vec![4, 6, 5, 3, 1, 0])
    );
    assert_eq!(
        offered(OracleEncryption::Required),
        (vec![17, 16, 15], vec![4, 6, 5, 3, 1])
    );
}

#[test]
fn an_answer_names_what_was_chosen_and_its_keys() {
    let clear = read_answer(&answer(0, 0, None)).unwrap();
    assert_eq!((clear.cipher, clear.checksum, clear.exchange), (None, None, None));

    let agreed = read_answer(&answer(17, 5, Some([&[2], &[9; 32], &[8; 32], &[7; 16]]))).unwrap();
    assert_eq!(
        agreed,
        Answer {
            cipher: Some(CipherKind::Aes256),
            checksum: Some(ChecksumKind::Sha256),
            exchange: Some(KeyExchange {
                generator: vec![2],
                prime: vec![9; 32],
                server_key: vec![8; 32],
                iv: vec![7; 16],
            }),
        }
    );
}

#[test]
fn an_error_is_the_servers_own_number() {
    let mut refused = message(&[service(ENCRYPTION, &[])]);
    let number = refused.len() - 4;
    refused[number..].copy_from_slice(&12660_u32.to_be_bytes());

    assert_eq!(read_answer(&refused), Err(Refusal::Server(12660)));
}

#[test]
fn no_answer_cut_short_or_changed_is_read_past_its_end() {
    let whole = answer(17, 5, Some([&[2], &[9; 32], &[8; 32], &[7; 16]]));
    for end in 0..whole.len() {
        assert!(
            matches!(read_answer(&whole[..end]), Err(Refusal::Malformed(_))),
            "{end}"
        );
    }
    for position in 0..whole.len() {
        let mut changed = whole.clone();
        changed[position] ^= 0xFF;
        let _ = read_answer(&changed);
    }
    for unknown in [answer(3, 0, None), answer(0, 9, None)] {
        assert!(matches!(read_answer(&unknown), Err(Refusal::Malformed(_))));
    }
}
