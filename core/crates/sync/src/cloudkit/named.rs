// Calls that name records, a fetch by name or a deletion, in the order the names came. A call stays under the 400 items
// per operation that CloudKit's `limitExceeded` documentation gives as its guideline, and one CloudKit still finds too
// large goes again in halves.

const NAMES_PER_CALL: usize = 200;

pub(crate) struct NamedCalls {
    // The calls left, the next one last.
    calls: Vec<Vec<String>>,
}

impl NamedCalls {
    pub(crate) fn new(names: &[String]) -> Self {
        Self {
            calls: names.chunks(NAMES_PER_CALL).rev().map(<[String]>::to_vec).collect(),
        }
    }

    // CloudKit answered `limitExceeded`: the call goes again as two, first half first. Only for a call of two names or
    // more; one name alone is the caller's to give up on.
    pub(crate) fn halve(&mut self, mut call: Vec<String>) {
        let second = call.split_off(call.len() / 2);
        self.calls.push(second);
        self.calls.push(call);
    }
}

impl Iterator for NamedCalls {
    type Item = Vec<String>;

    fn next(&mut self) -> Option<Vec<String>> {
        self.calls.pop()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_keep_the_names_in_order_and_a_halved_call_goes_first_half_first() {
        let names: Vec<String> = (0..450).map(|n| n.to_string()).collect();
        let mut calls = NamedCalls::new(&names);

        let first = calls.next().unwrap();
        calls.halve(first.clone());
        let sent: Vec<Vec<String>> = calls.collect();

        assert_eq!(first.len(), 200);
        assert_eq!(sent.iter().map(Vec::len).collect::<Vec<_>>(), [100, 100, 200, 50]);
        assert_eq!(sent.concat(), names);
    }
}
