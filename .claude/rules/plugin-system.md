---
paths:
  - "apple/Plugins/**/*"
  - "apple/Native/**/*"
  - "apple/Packages/TableProCore/Sources/TableProPluginKit/**/*"
  - "apple/Packages/TableProCore/Sources/TableProMySQLCore/**/*"
  - "apple/Packages/TableProCore/Sources/TableProPostgreSQLCore/**/*"
  - "apple/Packages/TableProCore/Sources/TableProRedisCore/**/*"
  - "apple/Packages/*/Package.swift"
  - "apple/project.yml"
  - "apple/TableProMobile/project.yml"
  - "apple/Configs/PluginKit.xcconfig"
  - ".github/plugin-registry.json"
  - "apple/scripts/*plugin*"
  - "apple/scripts/build-dameng.sh"
  - "apple/scripts/build-hana.sh"
---

# Plugins and PluginKit

A plugin that's already built has to keep loading in a newer app, so PluginKit is built with Library Evolution.

## ABI

- **Don't remove or change a published symbol**, even one nothing calls. A plugin that uses it stops loading.
- **What you can add:** a requirement with a default implementation (bridge it in `PluginDriverAdapter`), an initializer overload for a new field (mark the old one `@_disfavoredOverload`), or a case on an enum that isn't `@frozen`. Only freeze an enum whose cases will never grow.
- **Every ABI change raises `TABLEPRO_PLUGINKIT_VERSION`** in `apple/Configs/PluginKit.xcconfig` to one past the highest kit a `v*` tag shipped, including tags on `release/*`. Later changes before the next tag share that number. A `release/*` line never raises it.
- **A breaking change also raises `TABLEPRO_PLUGINKIT_MINIMUM_VERSION`** to the same number. Then the app refuses every plugin built before it.
- `verify.sh abi [base]` compares the ABI with the tag that shipped the highest kit and says what the versions should be. CI runs it on a plugin change. On a `release/*` line, for a pull request or a push, it allows no change at all.
- `TableProPluginKitVersion` stays an `<integer>` in each `Info.plist`, because shipped apps read it as one. That's why the source file fails `plutil -lint`.

## One PluginKit per process

A package product that depends on the `TableProPluginKit` package gives a plugin its own copy of PluginKit's types, and the app's casts to them fail. Code a plugin shares with the iOS app goes in a TableProCore product without PluginKit, such as `TableProMySQLCore`.

No CI job checks this. After you change a package manifest, a dependency or how a plugin links, check a Debug build:

- `<DerivedData>/Build/Products/Debug/TableProPluginKit.swiftmodule` doesn't exist.
- This prints nothing for the app, each plugin and each plugin test bundle:

  ```bash
  nm -m "$BIN" | grep -v undefined | grep -E '_\$s17TableProPluginKit[0-9A-Za-z_]*Mn$' \
    | awk '{print $NF}' | xcrun swift-demangle \
    | awk '!/\(extension in / || /\(extension in TableProPluginKit\)/'
  ```

## Building

- The `TablePro` scheme builds only the bundled plugins. Run `verify.sh plugins` after any change under `apple/Plugins/`, or a registry plugin's compile error goes unnoticed.
- `PluginMetadataRegistry` answers for a type until its plugin loads, so its entry has to match what the plugin declares. `PluginMetadataCuratedParityTests` compares them for the plugins you've built.
- The engines in `apple/Plugins/ColumnTypeCorpus/Corpus/` have a test table with a column for each type. Add a column when you add a type to `columnTypesByCategory`, and run `apple/scripts/probes/check-column-type-corpus.sh <engine>` after you change how a driver reads or writes values. SQLite's runs in `SQLiteDriverTests`. Fix a wrong cell in the driver, not in the corpus.

## Adding a driver

1. Add its target to `apple/project.yml` and to `RegistryPlugins`. A bundled one goes in `BundledPlugins` and the app's `copy: { destination: plugins }` instead.
2. Add a `DatabaseType` constant and its entry in `PluginMetadataRegistry`. Without the entry it never shows in New Connection.
3. For a registry plugin, add an entry with a `name` to `.github/plugin-registry.json`, keyed by the target.
4. Run `apple/scripts/ci/check-plugin-provides.py --write` to fill in the `TableProProvides*` keys that let the app load the plugin on first use.
5. Add its page and its row in the docs.

A plugin and its test bundle share a linkage template in `apple/project.yml`. Where its tests go: `.claude/rules/tests.md`.

## Rust and Go bridges

- Bridge code lives in `apple/Native/<X>Bridge`, built by `apple/scripts/build-<x>.sh`. The output stays beside the source and out of git.
- Rust can run inside the app. Wrap every export that does driver work in `catch_unwind`.
- Go can't, because nothing catches a panic on a goroutine the library starts. SAP HANA runs in its own process, `tablepro-hana-helper`, one per session.
- Toolchains and dependencies are pinned. A Dameng protocol change goes to the [rust-dameng](https://github.com/TableProApp/rust-dameng) fork first, then the pinned `rev` moves.
- Every executable inside a plugin is signed with Developer ID, the hardened runtime and a timestamp, or notarization fails.

## Releases

Each app tag builds and publishes every registry plugin at the app's version. A driver fix reaches stable users through a patch on `release/<X.Y>`.
