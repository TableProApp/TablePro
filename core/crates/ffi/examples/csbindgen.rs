// The GenerateBindings target runs it (windows/CONTRIBUTING.md, Change the core's API).

use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let mut outputs = std::env::args().skip(1);
    let (Some(window), Some(terminal)) = (outputs.next(), outputs.next()) else {
        return Err("usage: csbindgen <WindowMethods .cs file> <TerminalMethods .cs file>".into());
    };
    generate("window_abi.rs", "WindowMethods", |_| false, &window)?;
    generate(
        "terminal_abi.rs",
        "TerminalMethods",
        |name| name.starts_with("TP_TERM_"),
        &terminal,
    )
}

fn generate(source: &str, class: &str, constants: fn(&str) -> bool, output: &str) -> Result<(), Box<dyn Error>> {
    csbindgen::Builder::default()
        .input_extern_file(format!("{}/src/{source}", env!("CARGO_MANIFEST_DIR")))
        .csharp_generate_const_filter(constants)
        .csharp_dll_name("tablepro_ffi")
        .csharp_namespace("TablePro.Interop.Native")
        .csharp_class_name(class)
        .csharp_class_accessibility("internal")
        .generate_csharp_file(output)?;
    Ok(())
}
