use tablepro_test_support::conformance::{ValueCorpus, ValueCorpusEngine};

use crate::conformance_engine::LibsqlEngine;

impl ValueCorpusEngine for LibsqlEngine {
    fn value_corpus(&self) -> ValueCorpus {
        ValueCorpus::Sqlite
    }
}

tablepro_test_support::value_corpus_suite! {
    engine: LibsqlEngine,
    docker: true,
}
