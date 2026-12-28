use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    fmt::Write as _,
    fs,
    path::PathBuf,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RegistryFile {
    schema_version: u32,
    #[serde(default)]
    tools: Vec<ToolSpec>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ToolSpec {
    name: String,
    #[serde(default)]
    aliases: Vec<String>,
    help: String,
    #[serde(default)]
    required: Vec<String>,
    #[serde(default)]
    providers: Vec<String>,
    resources: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CatalogFile {
    schema_version: u32,
    #[serde(default)]
    name: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    aliases: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    option_sets: Vec<OptionSetSpec>,
    #[serde(default)]
    nodes: Vec<NodeSpec>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OptionSetSpec {
    id: String,
    #[serde(default)]
    options: Vec<OptionSpec>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OptionSpec {
    name: String,
    #[serde(default)]
    names: Vec<String>,
    description: String,
    #[serde(default)]
    detail: String,
    value_kind: String,
    #[serde(default)]
    values: Vec<ValueSpec>,
    #[serde(default)]
    optional: bool,
    #[serde(default)]
    repeatable: bool,
    #[serde(default)]
    conflicts: Vec<String>,
    #[serde(default)]
    requires: Vec<String>,
    #[serde(default)]
    positional: bool,
    provider: Option<String>,
    value_delimiter: Option<String>,
    #[serde(default = "default_true")]
    append_space: bool,
    #[serde(default)]
    short_cluster: bool,
    #[serde(default)]
    value_name: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ValueSpec {
    name: String,
    description: String,
    #[serde(default)]
    detail: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NodeSpec {
    path: String,
    #[serde(default)]
    name: String,
    description: String,
    #[serde(default)]
    detail: String,
    positional: String,
    #[serde(default)]
    children: Vec<String>,
    #[serde(default)]
    option_sets: Vec<String>,
    #[serde(default)]
    options: Vec<OptionSpec>,
    #[serde(default)]
    examples: Vec<String>,
    #[serde(default)]
    keywords: Vec<String>,
    provider: Option<String>,
    value_delimiter: Option<String>,
}

fn default_true() -> bool {
    true
}

fn has_chinese(value: &str) -> bool {
    value
        .chars()
        .any(|character| ('\u{3400}'..='\u{9fff}').contains(&character))
}

fn valid_provider(provider: &str, registry: &RegistryFile) -> bool {
    registry
        .tools
        .iter()
        .any(|tool| tool.providers.iter().any(|known| known == provider))
}

fn parse_delimiter(value: &Option<String>, where_: &str) -> Result<Option<char>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    let mut chars = value.chars();
    let Some(character) = chars.next() else {
        return Err(format!("{where_}: value_delimiter cannot be empty"));
    };
    if chars.next().is_some() {
        return Err(format!(
            "{where_}: value_delimiter must contain exactly one character"
        ));
    }
    Ok(Some(character))
}

fn validate(file: &CatalogFile, registry: &RegistryFile) -> Result<(), String> {
    if file.schema_version != SCHEMA_VERSION {
        return Err(format!(
            "schema_version {} is unsupported; expected {}",
            file.schema_version, SCHEMA_VERSION
        ));
    }
    for set in &file.option_sets {
        if !file.nodes.iter().any(|n| n.option_sets.contains(&set.id)) {
            return Err(format!("unreferenced option set: {}", set.id));
        }
    }
    for node in &file.nodes {
        if node.detail.contains("按 F1 查看") {
            return Err(format!("placeholder detail: {}", node.path));
        }
        if node.examples.is_empty() {
            return Err(format!("missing example: {}", node.path));
        }
        for example in &node.examples {
            if example.trim().is_empty() || example.contains('\n') || example.contains('\x1b') {
                return Err(format!("invalid example: {}", node.path));
            }
        }
    }
    let mut option_ids = BTreeSet::new();
    for set in &file.option_sets {
        if set.id.trim().is_empty() {
            return Err("option set id cannot be empty".to_owned());
        }
        if !option_ids.insert(&set.id) {
            return Err(format!("duplicate option set: {}", set.id));
        }
        let mut names = BTreeSet::new();
        for (index, option) in set.options.iter().enumerate() {
            validate_option(
                option,
                &format!("option_sets[{}].options[{}]", set.id, index),
                registry,
            )?;
            if !names.insert(&option.name) {
                return Err(format!(
                    "duplicate option {} in set {}",
                    option.name, set.id
                ));
            }
        }
    }

    let mut node_paths = BTreeSet::new();
    for (index, node) in file.nodes.iter().enumerate() {
        let where_ = format!("nodes[{index}] ({})", node.path);
        if node.path.trim().is_empty() || node.path.split_whitespace().next().is_none() {
            return Err(format!("{where_}: path cannot be empty"));
        }
        if !node_paths.insert(&node.path) {
            return Err(format!("duplicate node path: {}", node.path));
        }
        if node.description.trim().is_empty() || !has_chinese(&node.description) {
            return Err(format!(
                "{where_}: description must be non-empty Chinese text"
            ));
        }
        if node.detail.trim().is_empty() || !has_chinese(&node.detail) {
            return Err(format!("{where_}: detail must be non-empty Chinese text"));
        }
        if !matches!(
            node.positional.as_str(),
            "none" | "value" | "path" | "directory"
        ) {
            return Err(format!(
                "{where_}: positional must be none, value, path, or directory"
            ));
        }
        if let Some(provider) = &node.provider
            && !valid_provider(provider, registry)
        {
            return Err(format!("{where_}: unknown provider {provider}"));
        }
        parse_delimiter(&node.value_delimiter, &where_)?;
        for option_set in &node.option_sets {
            if !option_ids.contains(option_set) {
                return Err(format!("{where_}: unknown option set {option_set}"));
            }
        }
        for option in &node.options {
            validate_option(option, &format!("{where_}.options"), registry)?;
        }
    }

    for (canonical, aliases) in &file.aliases {
        if canonical.trim().is_empty() || aliases.iter().any(|alias| alias.trim().is_empty()) {
            return Err("aliases cannot contain empty names".to_owned());
        }
    }
    for node in &file.nodes {
        for child in &node.children {
            if !node_paths.contains(child) {
                return Err(format!(
                    "node {} references missing child {child}",
                    node.path
                ));
            }
        }
    }
    Ok(())
}

fn validate_option(
    option: &OptionSpec,
    where_: &str,
    registry: &RegistryFile,
) -> Result<(), String> {
    if !option.name.starts_with('-')
        || option.description == "参数选项"
        || option.detail.contains("按 F1 查看")
    {
        return Err(format!(
            "{where_}: invalid option or placeholder documentation"
        ));
    }
    if option.name.trim().is_empty() || option.name.chars().any(char::is_whitespace) {
        return Err(format!(
            "{where_}: option name must be non-empty and contain no spaces"
        ));
    }
    if option.description.trim().is_empty() || !has_chinese(&option.description) {
        return Err(format!(
            "{where_} {}: description must be non-empty Chinese text",
            option.name
        ));
    }
    if option.detail.trim().is_empty() || !has_chinese(&option.detail) {
        return Err(format!(
            "{where_} {}: detail must be non-empty Chinese text",
            option.name
        ));
    }
    if !matches!(
        option.value_kind.as_str(),
        "none" | "text" | "path" | "directory"
    ) {
        return Err(format!(
            "{where_} {}: value_kind must be none, text, path, or directory",
            option.name
        ));
    }
    if option.value_kind == "none" && !option.values.is_empty() {
        return Err(format!(
            "{where_} {}: flag options cannot have values",
            option.name
        ));
    }
    if option.value_kind != "none" && option.optional && option.values.is_empty() {
        // Free-form optional values are valid, for example --pretty[=<format>].
        // Keep this explicit branch so the rule is visible to future schema checks.
    }
    for value in &option.values {
        if value.name.trim().is_empty() || value.description.trim().is_empty() {
            return Err(format!(
                "{where_} {}: value names and descriptions are required",
                option.name
            ));
        }
        if !has_chinese(&value.description) {
            return Err(format!(
                "{where_} {}: value description must contain Chinese",
                option.name
            ));
        }
        if !value.detail.is_empty() && !has_chinese(&value.detail) {
            return Err(format!(
                "{where_} {}: value detail must contain Chinese",
                option.name
            ));
        }
    }
    if let Some(provider) = &option.provider
        && !valid_provider(provider, registry)
    {
        return Err(format!(
            "{where_} {}: unknown provider {provider}",
            option.name
        ));
    }
    parse_delimiter(
        &option.value_delimiter,
        &format!("{where_} {}", option.name),
    )?;
    Ok(())
}

fn validate_registry(registry: &RegistryFile, catalog: &CatalogFile) -> Result<(), String> {
    if registry.schema_version != 1 {
        return Err(format!(
            "unsupported tool registry schema {}",
            registry.schema_version
        ));
    }
    let mut names = BTreeSet::new();
    let mut aliases = BTreeSet::new();
    let mut providers = BTreeSet::new();
    let paths = catalog
        .nodes
        .iter()
        .map(|node| node.path.as_str())
        .collect::<BTreeSet<_>>();
    for tool in &registry.tools {
        if tool.name.trim().is_empty() || !names.insert(tool.name.to_ascii_lowercase()) {
            return Err(format!("duplicate or empty tool name: {}", tool.name));
        }
        if !paths.contains(tool.name.as_str()) {
            return Err(format!("tool {} has no built-in root node", tool.name));
        }
        if tool.help.trim().is_empty()
            || !matches!(tool.resources.as_str(), "none" | "local" | "manual")
        {
            return Err(format!(
                "tool {} has invalid help/resource policy",
                tool.name
            ));
        }
        for alias in &tool.aliases {
            if alias.trim().is_empty() || !aliases.insert(alias.to_ascii_lowercase()) {
                return Err(format!("duplicate or empty tool alias: {alias}"));
            }
            let registered = catalog
                .aliases
                .get(&tool.name)
                .is_some_and(|values| values.iter().any(|value| value.eq_ignore_ascii_case(alias)));
            if !registered {
                return Err(format!(
                    "tool {} alias {alias} is missing from catalog",
                    tool.name
                ));
            }
        }
        for required in &tool.required {
            let path = format!("{} {required}", tool.name);
            if !paths.contains(path.as_str()) {
                return Err(format!(
                    "tool {} is missing required context {required}",
                    tool.name
                ));
            }
        }
        for provider in &tool.providers {
            if provider.trim().is_empty() || !providers.insert(provider.clone()) {
                return Err(format!("duplicate or empty provider: {provider}"));
            }
        }
    }
    Ok(())
}

fn rust_str(value: &str) -> String {
    format!("{value:?}")
}

fn rust_str_slice(values: &[String]) -> String {
    if values.is_empty() {
        "&[]".to_owned()
    } else {
        format!(
            "&[{}]",
            values
                .iter()
                .map(|value| rust_str(value))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

fn rust_opt_str(value: &Option<String>) -> String {
    value
        .as_deref()
        .map(|value| format!("Some({})", rust_str(value)))
        .unwrap_or_else(|| "None".to_owned())
}

fn rust_opt_char(value: &Option<char>) -> String {
    value
        .map(|value| format!("Some({value:?})"))
        .unwrap_or_else(|| "None".to_owned())
}

fn expand_names(option: &OptionSpec) -> Vec<String> {
    let mut names = Vec::with_capacity(option.names.len() + 1);
    names.push(option.name.clone());
    for name in &option.names {
        if !names.contains(name) {
            names.push(name.clone());
        }
    }
    names
}

fn option_static(out: &mut String, option: &OptionSpec) {
    let delimiter = parse_delimiter(&option.value_delimiter, "generated option")
        .expect("catalog was validated");
    let mut values = String::from("&[");
    for (index, value) in option.values.iter().enumerate() {
        if index != 0 {
            values.push_str(", ");
        }
        let detail = if value.detail.is_empty() {
            value.description.clone()
        } else {
            value.detail.clone()
        };
        let _ = write!(
            values,
            "StaticValue {{ name: {}, description: {}, detail: {} }}",
            rust_str(&value.name),
            rust_str(&value.description),
            rust_str(&detail)
        );
    }
    values.push(']');
    let _ = writeln!(
        out,
        "        StaticOption {{ names: {}, description: {}, detail: {}, value_kind: {}, values: {}, optional_value: {}, repeatable: {}, conflicts: {}, requires: {}, positional: {}, provider: {}, value_delimiter: {}, append_space: {}, short_cluster: {}, value_name: {} }},",
        rust_str_slice(&expand_names(option)),
        rust_str(&option.description),
        rust_str(&option.detail),
        rust_str(&option.value_kind),
        values,
        option.optional,
        option.repeatable,
        rust_str_slice(&option.conflicts),
        rust_str_slice(&option.requires),
        option.positional,
        rust_opt_str(&option.provider),
        rust_opt_char(&delimiter),
        option.append_space,
        option.short_cluster,
        rust_str(&option.value_name),
    );
}

fn generate(file: &CatalogFile) -> String {
    let mut out = String::new();
    out.push_str("// @generated by build.rs from specs/builtin/*.toml; do not edit.\n");
    let _ = writeln!(
        out,
        "pub(crate) static BUILTIN_CATALOG_NAME: &str = {};",
        rust_str(&file.name)
    );
    let _ = writeln!(
        out,
        "pub(crate) static BUILTIN_CATALOG_VERSION: &str = {};\n",
        rust_str(&file.version)
    );
    out.push_str("pub(crate) static BUILTIN_OPTION_SETS: &[StaticOptionSet] = &[\n");
    for set in &file.option_sets {
        let _ = writeln!(
            out,
            "    StaticOptionSet {{ id: {}, options: &[",
            rust_str(&set.id)
        );
        for option in &set.options {
            option_static(&mut out, option);
        }
        out.push_str("    ] },\n");
    }
    out.push_str("];\n\n");

    out.push_str("pub(crate) static BUILTIN_NODES: &[StaticNode] = &[\n");
    for node in &file.nodes {
        let positional = rust_str(&node.positional);
        let mut inline_options = String::new();
        for option in &node.options {
            option_static(&mut inline_options, option);
        }
        let _ = writeln!(
            out,
            "    StaticNode {{ path: {}, name: {}, description: {}, detail: {}, positional: {}, children: {}, option_sets: {}, options: &[{inline_options}], examples: {}, keywords: {}, provider: {}, value_delimiter: {} }},",
            rust_str(&node.path),
            rust_str(&if node.name.is_empty() {
                node.path
                    .rsplit_once(' ')
                    .map(|(_, name)| name.to_owned())
                    .unwrap_or_else(|| node.path.clone())
            } else {
                node.name.clone()
            }),
            rust_str(&node.description),
            rust_str(&node.detail),
            positional,
            rust_str_slice(&node.children),
            rust_str_slice(&node.option_sets),
            rust_str_slice(&node.examples),
            rust_str_slice(&node.keywords),
            rust_opt_str(&node.provider),
            rust_opt_char(
                &parse_delimiter(&node.value_delimiter, "generated node")
                    .expect("catalog was validated")
            ),
        );
    }
    out.push_str("];\n\n");

    out.push_str("pub(crate) static BUILTIN_ALIASES: &[StaticAlias] = &[\n");
    for (canonical, aliases) in &file.aliases {
        let _ = writeln!(
            out,
            "    StaticAlias {{ canonical: {}, aliases: {} }},",
            rust_str(canonical),
            rust_str_slice(aliases)
        );
    }
    out.push_str("];\n\n");

    out.push_str("pub(crate) static BUILTIN_ROOT_DESCRIPTIONS: &[(&str, &str)] = &[\n");
    for node in &file.nodes {
        if !node.path.contains(' ') {
            let _ = writeln!(
                out,
                "    ({}, {}),",
                rust_str(&node.path),
                rust_str(&node.description)
            );
        }
    }
    out.push_str("];\n\n");

    out.push_str("pub(crate) static BUILTIN_DESCRIPTION_INVENTORY: &[&str] = &[\n");
    for node in &file.nodes {
        let _ = writeln!(out, "    {},", rust_str(&node.description));
        let _ = writeln!(out, "    {},", rust_str(&node.detail));
    }
    for set in &file.option_sets {
        for option in &set.options {
            let _ = writeln!(out, "    {},", rust_str(&option.description));
            let _ = writeln!(out, "    {},", rust_str(&option.detail));
            for value in &option.values {
                let _ = writeln!(out, "    {},", rust_str(&value.description));
                if !value.detail.is_empty() {
                    let _ = writeln!(out, "    {},", rust_str(&value.detail));
                }
            }
        }
    }
    out.push_str("];\n");
    out
}

fn generate_registry(registry: &RegistryFile) -> String {
    let mut out =
        String::from("// @generated by build.rs from specs/registry/tools.toml; do not edit.\n");
    out.push_str("pub static TOOLS: &[ToolDefinition] = &[\n");
    for tool in &registry.tools {
        let _ = writeln!(
            out,
            "    ToolDefinition {{ name: {}, aliases: {}, help: {}, required: {}, providers: {}, resources: {} }},",
            rust_str(&tool.name),
            rust_str_slice(&tool.aliases),
            rust_str(&tool.help),
            rust_str_slice(&tool.required),
            rust_str_slice(&tool.providers),
            rust_str(&tool.resources),
        );
    }
    out.push_str("];\n");
    out
}

#[cfg(windows)]
fn embed_legacy_json() {
    println!("cargo:rerun-if-changed=shell/legacy-json.cs");
    let windows =
        PathBuf::from(env::var_os("SystemRoot").expect("SystemRoot is required on Windows"));
    let shell = windows.join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let compiler = windows.join("Microsoft.NET/Framework64/v4.0.30319/csc.exe");
    let assembly = Command::new(shell)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "[System.Management.Automation.PSObject].Assembly.Location",
        ])
        .output()
        .expect("query Windows PowerShell 5.1 automation assembly");
    assert!(
        assembly.status.success(),
        "cannot locate Windows PowerShell 5.1 automation assembly"
    );
    let automation = PathBuf::from(
        String::from_utf8(assembly.stdout)
            .expect("assembly path is UTF-8")
            .trim(),
    );
    assert!(
        automation.is_file(),
        "missing Windows PowerShell automation assembly: {}",
        automation.display()
    );
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set by Cargo"));
    let dll = output.join("legacy-json.dll");
    let source = env::current_dir()
        .expect("read build directory")
        .join("shell")
        .join("legacy-json.cs");
    let compile = Command::new(compiler)
        .args([
            "/nologo".to_owned(),
            "/target:library".to_owned(),
            format!("/out:{}", dll.display()),
            "/reference:System.Web.Extensions.dll".to_owned(),
            "/reference:System.Core.dll".to_owned(),
            format!("/reference:{}", automation.display()),
            source.to_string_lossy().into_owned(),
        ])
        .output()
        .expect("compile PowerShell 5.1 JSON helper");
    assert!(
        compile.status.success(),
        "PowerShell 5.1 JSON helper compilation failed: {} {}",
        String::from_utf8_lossy(&compile.stdout),
        String::from_utf8_lossy(&compile.stderr)
    );
    let bytes = fs::read(dll).expect("read compiled PowerShell 5.1 JSON helper");
    assert!(
        !bytes.is_empty(),
        "compiled PowerShell 5.1 JSON helper is empty"
    );
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let value = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        encoded.push(TABLE[((value >> 18) & 63) as usize] as char);
        encoded.push(TABLE[((value >> 12) & 63) as usize] as char);
        encoded.push(if chunk.len() > 1 {
            TABLE[((value >> 6) & 63) as usize] as char
        } else {
            '='
        });
        encoded.push(if chunk.len() > 2 {
            TABLE[(value & 63) as usize] as char
        } else {
            '='
        });
    }
    fs::write(output.join("legacy-json.base64"), encoded)
        .expect("write embedded JSON helper base64");
}

#[cfg(windows)]
fn embed_direct_bridge() {
    println!("cargo:rerun-if-changed=shell/direct-bridge.cs");
    println!("cargo:rerun-if-changed=shell/native-overlay.cs");
    println!("cargo:rerun-if-changed=shell/direct.ps1");
    let compiler = PathBuf::from(env::var_os("SystemRoot").expect("SystemRoot"))
        .join("Microsoft.NET/Framework64/v4.0.30319/csc.exe");
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let dll = output.join("direct-bridge.dll");
    let result = Command::new(compiler)
        .args([
            "/nologo".to_owned(),
            "/target:library".to_owned(),
            "/optimize+".to_owned(),
            format!("/out:{}", dll.display()),
            "/reference:System.Core.dll".to_owned(),
            output
                .join("direct-diagnostics.cs")
                .to_string_lossy()
                .into_owned(),
            env::current_dir()
                .expect("build directory")
                .join("shell")
                .join("direct-bridge.cs")
                .to_string_lossy()
                .into_owned(),
            env::current_dir()
                .expect("build directory")
                .join("shell")
                .join("native-overlay.cs")
                .to_string_lossy()
                .into_owned(),
        ])
        .output()
        .expect("compile direct PSReadLine bridge at build time");
    assert!(
        result.status.success(),
        "direct bridge compilation failed: {} {}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}

fn embed_private_editor(linux: bool) {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    for path in [
        "global.json",
        "scripts/prepare-editor.py",
        "vendor/psreadline/EditorIntegration.cs",
        "vendor/psreadline/patches/2.0.0.patch",
        "vendor/psreadline/patches/2.4.5.patch",
        "vendor/psreadline/upstream.json",
    ] {
        println!("cargo:rerun-if-changed={path}");
        digest.update(path.as_bytes());
        digest.update([0]);
        digest.update(fs::read(path).expect("private editor build input"));
    }
    let root =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("target/private-editor");
    let manifest_path = root.join(if linux { "linux.json" } else { "manifest.json" });
    println!("cargo:rerun-if-changed={}", manifest_path.display());
    let manifest: serde_json::Value = serde_json::from_slice(&fs::read(&manifest_path).expect(
        "Prepare private PSReadLine with scripts/prepare-editor.py (Linux: scripts/prepare-linux-editor.py)",
    ))
    .expect("private editor build manifest");
    assert_eq!(
        manifest["source_sha256"].as_str(),
        Some(format!("{:x}", digest.finalize()).as_str()),
        "Private editor sources changed; rerun the private editor build"
    );
    let mut generated = String::from("pub const EDITOR_FILES: &[(&str, &str, &[u8], &str)] = &[\n");
    for module in manifest["modules"].as_array().expect("editor modules") {
        let version = module["version"].as_str().expect("editor version");
        if linux {
            assert_eq!(version, "2.4.5");
        }
        let root = root
            .join("modules")
            .join(version)
            .join("PSReadLine")
            .join(version);
        for file in module["files"].as_array().expect("editor files") {
            let relative = file["path"].as_str().expect("editor file name");
            assert!(
                std::path::Path::new(relative)
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_)))
            );
            let path = root.join(relative);
            let hash = format!(
                "{:x}",
                Sha256::digest(fs::read(&path).expect("editor asset"))
            );
            assert_eq!(
                file["sha256"].as_str(),
                Some(hash.as_str()),
                "Private editor asset changed"
            );
            println!("cargo:rerun-if-changed={}", path.display());
            writeln!(
                generated,
                "({version:?}, {relative:?}, include_bytes!({:?}), {hash:?}),",
                path.to_string_lossy()
            )
            .unwrap();
        }
    }
    generated.push_str("];\n");
    if linux {
        let check = |path: &std::path::Path, expected: &serde_json::Value| {
            println!("cargo:rerun-if-changed={}", path.display());
            let hash = format!(
                "{:x}",
                Sha256::digest(fs::read(path).expect("Linux editor input"))
            );
            assert_eq!(
                expected.as_str(),
                Some(hash.as_str()),
                "Rebuild the Linux editor"
            );
        };
        for path in [
            "scripts/prepare-linux-editor.py",
            "shell/adapters/StartupHook.cs",
            "shell/adapters/UnixBridge.cs",
            "shell/adapters/UnixBridge.csproj",
        ] {
            check(std::path::Path::new(path), &manifest["inputs"][path]);
        }
        let dll = root.join("linux/bin/UnixBridge/release/UnixBridge.dll");
        check(&dll, &manifest["bridge"]);
        // The lock is part of the verified editor source digest above.
        // Render the expected patch once, without consulting the module
        // actually loaded by pwsh. A conflicting module must still fail.
        let lock: serde_json::Value =
            serde_json::from_str(include_str!("vendor/psreadline/upstream.json"))
                .expect("private editor lock");
        let patch = lock["patch"].as_str().expect("private editor patch");
        assert!(
            patch.starts_with("blueberry-editor-v")
                && patch
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.')),
            "Invalid editor patch for PowerShell"
        );
        let template = include_str!("shell/adapters/enhanced.ps1");
        println!("cargo:rerun-if-changed=shell/adapters/enhanced.ps1");
        assert_eq!(template.matches("'@EDITOR_PATCH@'").count(), 1);
        let adapter = template.replace("@EDITOR_PATCH@", patch);
        writeln!(generated, "pub const ADAPTER: &str = {adapter:?};").unwrap();
        writeln!(
            generated,
            "pub const BRIDGE: &[u8] = include_bytes!({dll:?});"
        )
        .unwrap();
        println!("cargo:rustc-cfg=blueberry_linux_editor");
    }
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    fs::write(output.join("private_editor.rs"), generated).expect("embed private editor");
}

#[cfg(windows)]
fn embed_conpty() {
    use sha2::{Digest, Sha256};
    println!("cargo:rerun-if-changed=vendor/conpty/upstream.json");
    println!("cargo:rerun-if-changed=scripts/prepare-conpty.py");
    assert_eq!(
        env::var("CARGO_CFG_TARGET_ARCH").unwrap(),
        "x86_64",
        "The pinned ConPTY package currently supports Windows x64 only"
    );
    let spec: serde_json::Value =
        serde_json::from_slice(&fs::read("vendor/conpty/upstream.json").expect("ConPTY manifest"))
            .expect("valid ConPTY manifest");
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("target/conpty")
        .join(spec["version"].as_str().unwrap());
    let mut generated = String::from("const CONPTY_FILES: &[(&str, &[u8], &str)] = &[\n");
    for entry in spec["files"].as_array().unwrap() {
        let name = entry["path"].as_str().unwrap();
        let hash = entry["sha256"].as_str().unwrap();
        let path = root.join(name);
        println!("cargo:rerun-if-changed={}", path.display());
        let bytes =
            fs::read(&path).expect("Prepare ConPTY first: python scripts/prepare-conpty.py");
        assert_eq!(
            format!("{:x}", Sha256::digest(&bytes)),
            hash,
            "ConPTY payload digest mismatch"
        );
        writeln!(
            generated,
            "({name:?}, include_bytes!({:?}), {hash:?}),",
            path.to_string_lossy()
        )
        .unwrap();
    }
    generated.push_str("];\n");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("conpty.rs"),
        generated,
    )
    .unwrap();
}

fn generate_direct_diagnostics() {
    println!("cargo:rerun-if-changed=shell/direct-diagnostics.json");
    println!("cargo:rerun-if-changed=shell/direct-diagnostics.cs");
    let contract: serde_json::Value = serde_json::from_slice(
        &fs::read("shell/direct-diagnostics.json").expect("read diagnostic contract"),
    )
    .expect("parse diagnostic contract");
    assert_eq!(contract["version"], 1);
    let mut rust = String::from(
        "fn diagnostic_stage(value: &serde_json::Value) -> Option<&'static str> { match value[\"event\"].as_str()? {\n",
    );
    let mut cs = String::from(
        "namespace Blueberry.Direct { public static class DiagnosticContract { public static bool Valid(System.Collections.Generic.Dictionary<string,object> value) { string kind=Json.String(value,\"event\"), stage=Json.String(value,\"stage\"); switch(kind) {\n",
    );
    for (event, spec) in contract["events"].as_object().expect("diagnostic events") {
        assert_eq!(spec["unknown_stage"], "ignore");
        assert_eq!(spec["invalid_fields"], "ignore");
        writeln!(rust, "{event:?} => {{").unwrap();
        writeln!(cs, "case {event:?}: {{").unwrap();
        for field in spec["required_integer_fields"].as_array().unwrap() {
            let field = field.as_str().unwrap();
            writeln!(rust, "value[{field:?}].as_i64()?;").unwrap();
            writeln!(
                cs,
                "if(!value.ContainsKey({field:?}) || !(value[{field:?}] is long)) return false;"
            )
            .unwrap();
        }
        rust.push_str("match value[\"stage\"].as_str()? {\n");
        cs.push_str("switch(stage) {\n");
        for stage in spec["stages"].as_array().unwrap() {
            let stage = stage.as_str().unwrap();
            assert!(stage.bytes().all(|c| c.is_ascii_lowercase() || c == b'_'));
            writeln!(rust, "{stage:?} => Some({stage:?}),").unwrap();
            writeln!(cs, "case {stage:?}: return true;").unwrap();
        }
        rust.push_str("_ => None, } },\n");
        cs.push_str("default: return false; } }\n");
    }
    rust.push_str("_ => None, } }\n");
    cs.push_str("default: return false; } } } }\n");
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    fs::write(output.join("direct-diagnostics.rs"), rust).expect("write Rust diagnostics");
    fs::write(output.join("direct-diagnostics.cs"), &cs).expect("write C# diagnostics");
    assert_eq!(
        fs::read_to_string("shell/direct-diagnostics.cs")
            .expect("read standalone C# contract")
            .replace("\r\n", "\n"),
        cs,
        "Stale standalone diagnostic contract: copy OUT_DIR/direct-diagnostics.cs to shell/direct-diagnostics.cs"
    );
}

// A native GNU/Linux build embeds the Rust Readline builtin. It is never
// loaded by Blueberry itself, system startup files or native-only sessions.
fn embed_readline() {
    println!("cargo:rustc-check-cfg=cfg(blueberry_readline)");
    println!("cargo:rerun-if-changed=shell/adapters/readline.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux")
        || env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("gnu")
        || env::var_os("HOST") != env::var_os("TARGET")
    {
        return;
    }
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("readline.so");
    let status = Command::new(env::var_os("RUSTC").expect("RUSTC"))
        .args([
            "--edition=2024",
            "--crate-type=cdylib",
            "-Cpanic=abort",
            "-Copt-level=2",
            "-Cstrip=symbols",
            "shell/adapters/readline.rs",
            "-o",
        ])
        .arg(output)
        .status()
        .expect("compile the Bash adapter");
    assert!(status.success(), "failed to build the Readline adapter");
    println!("cargo:rustc-cfg=blueberry_readline");
}

fn main() {
    embed_readline();
    generate_direct_diagnostics();
    #[cfg(windows)]
    embed_conpty();
    #[cfg(windows)]
    embed_legacy_json();
    #[cfg(windows)]
    embed_direct_bridge();
    println!("cargo:rustc-check-cfg=cfg(blueberry_linux_editor)");
    println!("cargo:rerun-if-env-changed=BLUEBERRY_LINUX_EDITOR");
    if cfg!(windows) {
        embed_private_editor(false);
    } else if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux")
        && env::var("BLUEBERRY_LINUX_EDITOR").as_deref() == Ok("1")
    {
        embed_private_editor(true);
    }
    println!("cargo:rerun-if-changed=.git/HEAD");
    // HEAD contains a symbolic ref on normal checkouts, so committing on the
    // same branch does not change it. Resolve Git's paths for worktrees too.
    for name in ["HEAD", "index", "packed-refs"] {
        if let Ok(output) = Command::new("git")
            .args(["rev-parse", "--git-path", name])
            .output()
            && output.status.success()
        {
            println!(
                "cargo:rerun-if-changed={}",
                String::from_utf8_lossy(&output.stdout).trim()
            );
        }
    }
    if let Ok(output) = Command::new("git")
        .args(["symbolic-ref", "-q", "HEAD"])
        .output()
        && output.status.success()
        && let Ok(path) = Command::new("git")
            .args([
                "rev-parse",
                "--git-path",
                String::from_utf8_lossy(&output.stdout).trim(),
            ])
            .output()
        && path.status.success()
    {
        println!(
            "cargo:rerun-if-changed={}",
            String::from_utf8_lossy(&path.stdout).trim()
        );
    }
    for path in ["src", "shell", "Cargo.toml", "Cargo.lock"] {
        println!("cargo:rerun-if-changed={path}");
    }
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    let commit = env::var("GITHUB_SHA")
        .ok()
        .or_else(|| {
            Command::new("git")
                .args(["rev-parse", "HEAD"])
                .output()
                .ok()
                .filter(|output| output.status.success())
                .and_then(|output| String::from_utf8(output.stdout).ok())
                .map(|value| value.trim().to_owned())
        })
        .unwrap_or_else(|| "unknown".into());
    let build_time = env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
        });
    println!("cargo:rustc-env=BLUEBERRY_BUILD_COMMIT={commit}");
    let dirty = Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=normal"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| !output.stdout.is_empty())
        .unwrap_or(true);
    println!("cargo:rustc-env=BLUEBERRY_BUILD_DIRTY={dirty}");
    println!(
        "cargo:rustc-env=BLUEBERRY_BUILD_PROFILE={}",
        env::var("PROFILE").unwrap_or_else(|_| "unknown".into())
    );
    println!("cargo:rustc-env=BLUEBERRY_BUILD_TIME_UNIX={build_time}");
    println!("cargo:rerun-if-changed=specs/builtin");
    println!("cargo:rerun-if-changed=specs/registry/tools.toml");
    let catalog_dir = PathBuf::from("specs/builtin");
    let mut sources = fs::read_dir(&catalog_dir)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", catalog_dir.display()))
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "toml")
        })
        .collect::<Vec<_>>();
    sources.sort();
    let mut file = CatalogFile {
        schema_version: SCHEMA_VERSION,
        name: String::new(),
        version: String::new(),
        aliases: BTreeMap::new(),
        option_sets: Vec::new(),
        nodes: Vec::new(),
    };
    for source in &sources {
        println!("cargo:rerun-if-changed={}", source.display());
        let text = fs::read_to_string(source)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", source.display()));
        let fragment: CatalogFile = toml::from_str(&text)
            .unwrap_or_else(|error| panic!("cannot parse {}: {error}", source.display()));
        if fragment.schema_version != SCHEMA_VERSION {
            panic!("invalid schema in {}", source.display());
        }
        if !fragment.name.is_empty() {
            file.name = fragment.name;
        }
        if !fragment.version.is_empty() {
            file.version = fragment.version;
        }
        for (canonical, aliases) in fragment.aliases {
            if file.aliases.insert(canonical.clone(), aliases).is_some() {
                panic!("duplicate alias root {canonical} in {}", source.display());
            }
        }
        file.option_sets.extend(fragment.option_sets);
        file.nodes.extend(fragment.nodes);
    }
    if sources.is_empty() || file.name.is_empty() || file.version.is_empty() {
        panic!("specs/builtin must contain catalog metadata and tool fragments");
    }
    for node in &mut file.nodes {
        for child in &mut node.children {
            if !child.contains(' ') {
                *child = format!("{} {child}", node.path);
            }
        }
    }
    let registry_source = PathBuf::from("specs/registry/tools.toml");
    let registry_text = fs::read_to_string(&registry_source).unwrap_or_else(|error| {
        panic!("cannot read {}: {error}", registry_source.display());
    });
    let registry: RegistryFile = toml::from_str(&registry_text).unwrap_or_else(|error| {
        panic!("cannot parse {}: {error}", registry_source.display());
    });
    if let Err(error) = validate_registry(&registry, &file) {
        panic!("invalid {}: {error}", registry_source.display());
    }
    if let Err(error) = validate(&file, &registry) {
        panic!("invalid built-in catalog: {error}");
    }
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set by Cargo"));
    fs::write(out_dir.join("builtin_specs.rs"), generate(&file))
        .expect("write generated builtin_specs.rs");
    fs::write(
        out_dir.join("tool_registry.rs"),
        generate_registry(&registry),
    )
    .expect("write generated tool_registry.rs");
}
