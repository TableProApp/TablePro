use tablepro_test_support::conformance::{ValueCorpus, ValueCorpusEngine};

use crate::conformance_engine::OracleEngine;

impl ValueCorpusEngine for OracleEngine {
    fn value_corpus(&self) -> ValueCorpus {
        if self.indents_xml() {
            ValueCorpus::Oracle21
        } else {
            ValueCorpus::Oracle
        }
    }
}

mod suite {
    use crate::conformance_engine::OracleEngine;

    tablepro_test_support::value_corpus_suite! {
        engine: OracleEngine,
        docker: true,
    }
}
