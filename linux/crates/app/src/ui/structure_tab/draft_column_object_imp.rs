use std::cell::{Cell, RefCell};
use std::marker::PhantomData;
use std::sync::OnceLock;

use glib::subclass::Signal;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use tablepro_core::ddl::{DraftColumn, DraftType};

use super::draft_column_object::UnparsedDefault;

#[derive(glib::Properties)]
#[properties(wrapper_type = super::draft_column_object::DraftColumnObject)]
pub struct DraftColumnObject {
    pub(super) column: RefCell<DraftColumn>,
    pub(super) unparsed_default: RefCell<Option<UnparsedDefault>>,
    /// Whether the column took NULL before it joined the primary key,
    /// given back when it leaves.
    pub(super) nullable_before_key: Cell<Option<bool>>,
    #[property(get = Self::name)]
    name: PhantomData<String>,
    #[property(get = Self::type_text)]
    type_text: PhantomData<String>,
    #[property(get = Self::nullable)]
    nullable: PhantomData<bool>,
    #[property(get = Self::primary_key)]
    primary_key: PhantomData<bool>,
    #[property(get = Self::auto_increment)]
    auto_increment: PhantomData<bool>,
    /// Why the engine's parser refused the default the user typed.
    #[property(get = Self::default_error)]
    default_error: PhantomData<Option<String>>,
}

/// What an object made by `glib::Object::new` rather than
/// `DraftColumnObject::new` holds: a column with no name or type.
impl Default for DraftColumnObject {
    fn default() -> Self {
        Self {
            column: RefCell::new(DraftColumn::new(String::new(), DraftType::Typed(String::new()))),
            unparsed_default: RefCell::default(),
            nullable_before_key: Cell::default(),
            name: PhantomData,
            type_text: PhantomData,
            nullable: PhantomData,
            primary_key: PhantomData,
            auto_increment: PhantomData,
            default_error: PhantomData,
        }
    }
}

#[glib::object_subclass]
impl ObjectSubclass for DraftColumnObject {
    const NAME: &'static str = "TableProDraftColumnObject";
    type Type = super::draft_column_object::DraftColumnObject;
}

#[glib::derived_properties]
impl ObjectImpl for DraftColumnObject {
    fn signals() -> &'static [Signal] {
        static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
        SIGNALS.get_or_init(|| vec![Signal::builder("restored").build()])
    }
}

impl DraftColumnObject {
    fn name(&self) -> String {
        self.column.borrow().name.clone()
    }

    fn type_text(&self) -> String {
        self.column.borrow().column_type.text().to_owned()
    }

    fn nullable(&self) -> bool {
        self.column.borrow().nullable
    }

    fn primary_key(&self) -> bool {
        self.column.borrow().primary_key
    }

    fn auto_increment(&self) -> bool {
        self.column.borrow().auto_increment
    }

    fn default_error(&self) -> Option<String> {
        self.unparsed_default
            .borrow()
            .as_ref()
            .map(|unparsed| unparsed.error.clone())
    }
}
