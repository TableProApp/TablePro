use tablepro_core::debug::{DebugLocation, DebugTarget, DebugUnit, DebugUnitKind};

pub(super) use crate::dialect::{quote as quoted, string_literal as literal};

pub(super) const ALL_KINDS: [DebugUnitKind; 7] = [
    DebugUnitKind::Procedure,
    DebugUnitKind::Function,
    DebugUnitKind::Package,
    DebugUnitKind::PackageBody,
    DebugUnitKind::Trigger,
    DebugUnitKind::Type,
    DebugUnitKind::TypeBody,
];

// As the dictionary names the type of an object.
pub(super) fn keyword(kind: DebugUnitKind) -> &'static str {
    match kind {
        DebugUnitKind::Procedure => "PROCEDURE",
        DebugUnitKind::Function => "FUNCTION",
        DebugUnitKind::Package => "PACKAGE",
        DebugUnitKind::PackageBody => "PACKAGE BODY",
        DebugUnitKind::Trigger => "TRIGGER",
        DebugUnitKind::Type => "TYPE",
        DebugUnitKind::TypeBody => "TYPE BODY",
    }
}

pub(super) fn kind_of(keyword_text: &str) -> Option<DebugUnitKind> {
    ALL_KINDS.into_iter().find(|kind| keyword(*kind) == keyword_text)
}

// The middle of `$Oracle/<Kind>/<OWNER>/<NAME>`.
fn class_kind(kind: DebugUnitKind) -> &'static str {
    match kind {
        DebugUnitKind::Procedure => "Procedure",
        DebugUnitKind::Function => "Function",
        DebugUnitKind::Package => "Package",
        DebugUnitKind::PackageBody => "PackageBody",
        DebugUnitKind::Trigger => "Trigger",
        DebugUnitKind::Type => "Type",
        DebugUnitKind::TypeBody => "TypeBody",
    }
}

// DBMS_DEBUG's namespaces: 1 holds specifications and standalone units, 2 bodies, 3 triggers.
pub(super) fn namespace(kind: DebugUnitKind) -> u8 {
    match kind {
        DebugUnitKind::Procedure | DebugUnitKind::Function | DebugUnitKind::Package | DebugUnitKind::Type => 1,
        DebugUnitKind::PackageBody | DebugUnitKind::TypeBody => 2,
        DebugUnitKind::Trigger => 3,
    }
}

pub(super) fn kind_in_namespace(namespace: i64, library_unit_type: Option<i64>) -> Option<DebugUnitKind> {
    match (namespace, library_unit_type) {
        (1, Some(7)) => Some(DebugUnitKind::Procedure),
        (1, Some(8)) => Some(DebugUnitKind::Function),
        (1, Some(9)) => Some(DebugUnitKind::Package),
        (1, Some(13)) => Some(DebugUnitKind::Type),
        (2, Some(11)) => Some(DebugUnitKind::PackageBody),
        (2, Some(14)) => Some(DebugUnitKind::TypeBody),
        (3, _) => Some(DebugUnitKind::Trigger),
        _ => None,
    }
}

pub(super) fn has_subprograms(kind: DebugUnitKind) -> bool {
    matches!(
        kind,
        DebugUnitKind::Package | DebugUnitKind::PackageBody | DebugUnitKind::Type | DebugUnitKind::TypeBody
    )
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Unit {
    pub(super) owner: String,
    pub(super) name: String,
    pub(super) kind: DebugUnitKind,
}

impl Unit {
    pub(super) fn new(owner: impl Into<String>, name: impl Into<String>, kind: DebugUnitKind) -> Self {
        Self {
            owner: owner.into(),
            name: name.into(),
            kind,
        }
    }

    // `TYPE/OWNER/NAME`. A quoted name may hold a slash itself.
    pub(super) fn identity(&self) -> String {
        [keyword(self.kind), &self.owner, &self.name].map(escape).join("/")
    }

    pub(super) fn from_identity(identity: &str) -> Option<Self> {
        let parts: Vec<String> = identity.split('/').map(unescape).collect();
        match parts.as_slice() {
            [kind, owner, name] => Some(Self::new(owner, name, kind_of(kind)?)),
            _ => None,
        }
    }

    pub(super) fn with_kind(&self, kind: DebugUnitKind) -> Self {
        Self::new(&self.owner, &self.name, kind)
    }

    // The body holds the code a package or a type runs.
    pub(super) fn code_unit(&self) -> Self {
        match self.kind {
            DebugUnitKind::Package => self.with_kind(DebugUnitKind::PackageBody),
            DebugUnitKind::Type => self.with_kind(DebugUnitKind::TypeBody),
            _ => self.clone(),
        }
    }

    pub(super) fn class_name(&self) -> String {
        format!("$Oracle/{}/{}/{}", class_kind(self.kind), self.owner, self.name)
    }

    pub(super) fn class_signature(&self) -> String {
        format!("L{};", self.class_name())
    }

    // None for anonymous blocks, built-in types and the classes of local types, whose paths are longer.
    pub(super) fn from_class_signature(signature: &str) -> Option<Self> {
        let path = signature.strip_prefix("L$Oracle/")?.strip_suffix(';')?;
        let mut parts = path.split('/');
        let (kind, owner, name) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some() || owner.is_empty() || name.is_empty() {
            return None;
        }
        let kind = ALL_KINDS.into_iter().find(|candidate| class_kind(*candidate) == kind)?;
        Some(Self::new(owner, name, kind))
    }

    // Keeps the unit's other settings. A package compiles only its body, so nothing that depends on the
    // specification is invalidated.
    pub(super) fn compile_for_debug(&self) -> String {
        let (object, part) = match self.kind {
            DebugUnitKind::Procedure => ("PROCEDURE", ""),
            DebugUnitKind::Function => ("FUNCTION", ""),
            DebugUnitKind::Package | DebugUnitKind::PackageBody => ("PACKAGE", " BODY"),
            DebugUnitKind::Trigger => ("TRIGGER", ""),
            DebugUnitKind::Type | DebugUnitKind::TypeBody => ("TYPE", " BODY"),
        };
        format!(
            "ALTER {object} {}.{} COMPILE{part} PLSQL_OPTIMIZE_LEVEL=1 REUSE SETTINGS",
            quoted(&self.owner),
            quoted(&self.name)
        )
    }

    pub(super) fn target(&self) -> DebugTarget {
        DebugTarget {
            identity: self.identity(),
            schema: Some(self.owner.clone()),
            name: self.name.clone(),
            kind: self.kind,
        }
    }

    pub(super) fn described(&self) -> DebugUnit {
        DebugUnit {
            identity: self.identity(),
            schema: Some(self.owner.clone()),
            name: self.name.clone(),
            kind: self.kind,
        }
    }

    pub(super) fn at(&self, line: u32) -> DebugLocation {
        DebugLocation {
            unit: self.described(),
            line,
        }
    }
}

// One overload of a unit's subprogram, or the standalone routine itself.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Entry {
    pub(super) unit: Unit,
    pub(super) subprogram: String,
    pub(super) subprogram_id: i64,
}

impl Entry {
    pub(super) fn identity(&self) -> String {
        format!(
            "{}/{}/{}",
            self.unit.identity(),
            escape(&self.subprogram),
            self.subprogram_id
        )
    }

    pub(super) fn from_identity(identity: &str) -> Option<Self> {
        let parts: Vec<String> = identity.split('/').map(unescape).collect();
        match parts.as_slice() {
            [kind, owner, name, subprogram, id] => Some(Self {
                unit: Unit::new(owner, name, kind_of(kind)?),
                subprogram: subprogram.clone(),
                subprogram_id: id.parse().ok()?,
            }),
            _ => None,
        }
    }

    pub(super) fn is_packaged(&self) -> bool {
        has_subprograms(self.unit.kind)
    }
}

// `L$Oracle/Builtin/NUMBER;` reads NUMBER, and a local type reads its own name.
pub(super) fn type_name(signature: &str) -> String {
    let path = signature.strip_prefix('L').unwrap_or(signature);
    let path = path.strip_suffix(';').unwrap_or(path);
    path.rsplit('/')
        .find(|part| !part.is_empty())
        .unwrap_or(path)
        .to_owned()
}

pub(super) fn escape(part: &str) -> String {
    part.replace('%', "%25").replace('/', "%2F")
}

fn unescape(part: &str) -> String {
    part.replace("%2F", "/").replace("%25", "%")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(name: &str) -> Unit {
        Unit::new("PROBE", name, DebugUnitKind::PackageBody)
    }

    #[test]
    fn class_signatures_map_to_units_and_back() {
        for (signature, unit) in [
            ("L$Oracle/PackageBody/PROBE/PKG_CALC;", body("PKG_CALC")),
            (
                "L$Oracle/Package/PROBE/PKG_CALC;",
                Unit::new("PROBE", "PKG_CALC", DebugUnitKind::Package),
            ),
            (
                "L$Oracle/Procedure/PROBE/P_WRITE;",
                Unit::new("PROBE", "P_WRITE", DebugUnitKind::Procedure),
            ),
            (
                "L$Oracle/Function/PROBE/F_CALC;",
                Unit::new("PROBE", "F_CALC", DebugUnitKind::Function),
            ),
        ] {
            assert_eq!(Unit::from_class_signature(signature).as_ref(), Some(&unit));
            assert_eq!(unit.class_signature(), signature);
        }
        assert_eq!(body("PKG_CALC").class_name(), "$Oracle/PackageBody/PROBE/PKG_CALC");
    }

    #[test]
    fn blocks_builtins_and_local_types_are_not_units() {
        for signature in [
            "L$Oracle/Block/PROBE/B5b7fkkBPUBJ4f33OXgisXQ;",
            "L$Oracle/Builtin/NUMBER;",
            "L$Oracle/Function/PROBE/F_CALC/F_CALC/T_NUMS;",
            "Ljava/lang/String;",
        ] {
            assert_eq!(Unit::from_class_signature(signature), None, "{signature}");
        }
    }

    #[test]
    fn an_identity_keeps_names_that_hold_slashes_and_percents() {
        let unit = Unit::new("A/B%", "x/y%2F", DebugUnitKind::PackageBody);

        assert_eq!(unit.identity(), "PACKAGE BODY/A%2FB%25/x%2Fy%252F");
        assert_eq!(Unit::from_identity(&unit.identity()), Some(unit));
        assert_eq!(Unit::from_identity("VIEW/PROBE/V"), None);
    }

    #[test]
    fn an_entry_identity_carries_the_subprogram_and_its_id() {
        let entry = Entry {
            unit: body("PKG_CALC"),
            subprogram: "ADD_TAX".to_owned(),
            subprogram_id: 2,
        };

        assert_eq!(entry.identity(), "PACKAGE BODY/PROBE/PKG_CALC/ADD_TAX/2");
        assert_eq!(Entry::from_identity(&entry.identity()), Some(entry.clone()));
        assert!(entry.is_packaged());
    }

    #[test]
    fn compiling_for_debug_keeps_the_settings_and_quotes_the_names() {
        assert_eq!(
            body("PKG_CALC").compile_for_debug(),
            "ALTER PACKAGE \"PROBE\".\"PKG_CALC\" COMPILE BODY PLSQL_OPTIMIZE_LEVEL=1 REUSE SETTINGS"
        );
        assert_eq!(
            Unit::new("PROBE", "P\"Q", DebugUnitKind::Procedure).compile_for_debug(),
            "ALTER PROCEDURE \"PROBE\".\"P\"\"Q\" COMPILE PLSQL_OPTIMIZE_LEVEL=1 REUSE SETTINGS"
        );
        assert_eq!(
            Unit::new("PROBE", "F_CALC", DebugUnitKind::Function).compile_for_debug(),
            "ALTER FUNCTION \"PROBE\".\"F_CALC\" COMPILE PLSQL_OPTIMIZE_LEVEL=1 REUSE SETTINGS"
        );
    }

    #[test]
    fn library_unit_types_map_to_kinds() {
        assert_eq!(kind_in_namespace(2, Some(11)), Some(DebugUnitKind::PackageBody));
        assert_eq!(kind_in_namespace(1, Some(7)), Some(DebugUnitKind::Procedure));
        assert_eq!(kind_in_namespace(1, Some(8)), Some(DebugUnitKind::Function));
        assert_eq!(kind_in_namespace(1, Some(9)), Some(DebugUnitKind::Package));
        assert_eq!(kind_in_namespace(0, Some(0)), None);
        assert_eq!(namespace(DebugUnitKind::PackageBody), 2);
        assert_eq!(namespace(DebugUnitKind::Function), 1);
    }

    #[test]
    fn type_names_come_from_signatures() {
        assert_eq!(type_name("L$Oracle/Builtin/NUMBER;"), "NUMBER");
        assert_eq!(type_name("L$Oracle/Function/PROBE/F_CALC/F_CALC/T_REC;"), "T_REC");
    }
}
