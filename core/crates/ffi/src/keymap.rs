use tablepro_core::keymap::{self, Chord, CommandContext, KeymapAction, KeymapError, Platform, ResolvedBinding};

use crate::error::CoreError;

// The platform is the caller's, never the build target's, so any host reads any platform's rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum KeymapPlatformTag {
    MacOs,
    Linux,
    Windows,
}

impl From<KeymapPlatformTag> for Platform {
    fn from(platform: KeymapPlatformTag) -> Self {
        match platform {
            KeymapPlatformTag::MacOs => Self::MacOs,
            KeymapPlatformTag::Linux => Self::Linux,
            KeymapPlatformTag::Windows => Self::Windows,
        }
    }
}

// `action` is the name the keymap file uses, so a new action needs no change to the generated bindings.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct KeymapBindingInfo {
    pub action: String,
    pub key: String,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub cmd: bool,
    // Read as Cmd to Ctrl from the source app's macOS keys, which it published alone.
    pub derived: bool,
}

impl From<ResolvedBinding> for KeymapBindingInfo {
    fn from(binding: ResolvedBinding) -> Self {
        Self {
            action: binding.action.as_str().to_owned(),
            key: binding.chord.key,
            ctrl: binding.chord.ctrl,
            shift: binding.chord.shift,
            alt: binding.chord.alt,
            cmd: binding.chord.cmd,
            derived: binding.derived,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct KeymapPresetInfo {
    pub id: String,
    pub name: String,
}

fn keymap_error(error: KeymapError) -> CoreError {
    CoreError::failed(error.code(), error.to_string())
}

// Fails with a keymap.* code.
#[uniffi::export]
pub fn keymap_preset(id: String, platform: KeymapPlatformTag) -> Result<Vec<KeymapBindingInfo>, CoreError> {
    Ok(keymap::preset(&id, platform.into())
        .map_err(keymap_error)?
        .into_iter()
        .map(KeymapBindingInfo::from)
        .collect())
}

#[uniffi::export]
pub fn keymap_presets(platform: KeymapPlatformTag) -> Result<Vec<KeymapPresetInfo>, CoreError> {
    let platform = Platform::from(platform);
    Ok(keymap::presets()
        .map_err(keymap_error)?
        .into_iter()
        .filter(|preset| preset.platforms.contains(&platform))
        .map(|preset| KeymapPresetInfo {
            id: preset.id,
            name: preset.name,
        })
        .collect())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum KeymapContextTag {
    Global,
    Editor,
    Grid,
}

impl From<CommandContext> for KeymapContextTag {
    fn from(context: CommandContext) -> Self {
        match context {
            CommandContext::Global => Self::Global,
            CommandContext::Editor => Self::Editor,
            CommandContext::Grid => Self::Grid,
        }
    }
}

// None for an action the keymap file does not name.
#[uniffi::export]
pub fn keymap_action_context(action: String) -> Option<KeymapContextTag> {
    KeymapAction::from_name(&action).map(|action| action.context().into())
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct KeymapConflictInfo {
    pub first: String,
    pub second: String,
    pub key: String,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub cmd: bool,
}

// Two actions on one chord where both can be reached at once. A binding for an action the file does not name is left
// out, so an app checks its own commands itself.
#[uniffi::export]
pub fn keymap_conflicts(bindings: Vec<KeymapBindingInfo>) -> Vec<KeymapConflictInfo> {
    let known: Vec<(KeymapAction, Chord)> = bindings
        .into_iter()
        .filter_map(|binding| {
            KeymapAction::from_name(&binding.action).map(|action| {
                (
                    action,
                    Chord {
                        key: binding.key,
                        ctrl: binding.ctrl,
                        shift: binding.shift,
                        alt: binding.alt,
                        cmd: binding.cmd,
                    },
                )
            })
        })
        .collect();
    keymap::conflicts(&known)
        .into_iter()
        .map(|conflict| KeymapConflictInfo {
            first: conflict.first.as_str().to_owned(),
            second: conflict.second.as_str().to_owned(),
            key: conflict.chord.key,
            ctrl: conflict.chord.ctrl,
            shift: conflict.chord.shift,
            alt: conflict.chord.alt,
            cmd: conflict.chord.cmd,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(action: &str, key: &str) -> KeymapBindingInfo {
        KeymapBindingInfo {
            action: action.to_owned(),
            key: key.to_owned(),
            ctrl: true,
            shift: false,
            alt: false,
            cmd: false,
            derived: false,
        }
    }

    #[test]
    fn an_action_names_where_its_key_reaches() {
        assert_eq!(
            keymap_action_context("executeQuery".to_owned()),
            Some(KeymapContextTag::Editor)
        );
        assert_eq!(keymap_action_context("addRow".to_owned()), Some(KeymapContextTag::Grid));
        assert_eq!(
            keymap_action_context("refresh".to_owned()),
            Some(KeymapContextTag::Global)
        );
        assert_eq!(keymap_action_context("openValueEditor".to_owned()), None);
    }

    #[test]
    fn only_actions_reached_at_once_conflict() {
        let conflicts = keymap_conflicts(vec![
            binding("formatQuery", "d"),
            binding("duplicateRow", "d"),
            binding("refresh", "r"),
            binding("findAndReplace", "r"),
            binding("openValueEditor", "r"),
        ]);

        assert_eq!(
            conflicts,
            vec![KeymapConflictInfo {
                first: "refresh".to_owned(),
                second: "findAndReplace".to_owned(),
                key: "r".to_owned(),
                ctrl: true,
                shift: false,
                alt: false,
                cmd: false,
            }]
        );
    }

    #[test]
    fn no_bundled_preset_has_a_conflict() {
        for platform in [
            KeymapPlatformTag::MacOs,
            KeymapPlatformTag::Linux,
            KeymapPlatformTag::Windows,
        ] {
            for preset in keymap_presets(platform).expect("the presets") {
                let bindings = keymap_preset(preset.id.clone(), platform).expect("a preset");
                assert_eq!(keymap_conflicts(bindings), Vec::new(), "{} {platform:?}", preset.id);
            }
        }
    }
}
