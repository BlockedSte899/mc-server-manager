//! Shared by the packaging example and regression tests; no GUI dependency.
use serde_json::Value;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const PACKAGER_VERSION: &str = "0.11.8";
pub const APP_ID: &str = "dev.mcsm.manager";

pub fn workspace_version(root: &Path) -> Result<String, String> {
    let text = fs::read_to_string(root.join("Cargo.toml")).map_err(|e| e.to_string())?;
    let value: toml::Value = toml::from_str(&text).map_err(|e| e.to_string())?;
    let version = value["workspace"]["package"]["version"]
        .as_str()
        .ok_or("Missing workspace version")?;
    validate_version(version)?;
    Ok(version.into())
}

fn validate_version(version: &str) -> Result<(), String> {
    let parts: Vec<_> = version.split('.').collect();
    if parts.len() != 3
        || parts.iter().any(|p| {
            p.is_empty()
                || !p.bytes().all(|b| b.is_ascii_digit())
                || (p.len() > 1 && p.starts_with('0'))
        })
    {
        return Err("Expected stable MAJOR.MINOR.PATCH version".into());
    }
    Ok(())
}

pub fn validate_tag(version: &str, tag: &str) -> Result<(), String> {
    validate_version(version)?;
    if tag != format!("v{version}") {
        return Err("Release tag must equal v + workspace version".into());
    }
    Ok(())
}

fn platform(value: &str) -> Result<&str, String> {
    match value {
        "linux" | "windows" => Ok(value),
        _ => Err("Expected linux or windows".into()),
    }
}

pub fn config(root: &Path, target: &str) -> Result<Value, String> {
    platform(target)?;
    let template = fs::read(root.join(format!("packaging/packager-{target}.json")))
        .map_err(|e| e.to_string())?;
    let mut value: Value = serde_json::from_slice(&template).map_err(|e| e.to_string())?;
    if value["identifier"] != APP_ID {
        return Err("Application identifier changed".into());
    }
    value["version"] = workspace_version(root)?.into();
    // cargo-packager changes cwd to the config's parent. Resolve ALL source/
    // output paths from the repository root, not the generated config directory.
    for key in ["licenseFile", "binariesDir", "outDir"] {
        absolutize(root, &mut value[key])?;
    }
    for icon in value["icons"].as_array_mut().ok_or("Missing icons")? {
        absolutize(root, icon)?;
    }
    let has_wix = target == "windows"
        && value["formats"]
            .as_array()
            .is_some_and(|formats| formats.iter().any(|format| format.as_str() == Some("wix")));
    if let Some(resources) = value["resources"].as_array_mut() {
        for resource in resources {
            absolutize(root, &mut resource["src"])?;
            if has_wix {
                // 0.11.8 emits WiX <File Source=...> without Name: target
                // directories work, but the installed basename comes from src.
                let source = Path::new(resource["src"].as_str().ok_or("Expected resource source")?);
                let destination = Path::new(
                    resource["target"]
                        .as_str()
                        .ok_or("Expected resource target")?,
                );
                let source_name = source
                    .file_name()
                    .ok_or("Missing resource source filename")?;
                let destination_name = destination
                    .file_name()
                    .ok_or("Missing resource target filename")?;
                if source_name != destination_name {
                    return Err(format!(
                        "cargo-packager {PACKAGER_VERSION} WiX does not support resource file renames: {} -> {}; keep the same basename (directory relocation is supported)",
                        source.display(), destination.display()
                    ));
                }
            }
        }
    }
    if target == "windows" {
        absolutize(root, &mut value["nsis"]["installerIcon"])?;
        absolutize(root, &mut value["nsis"]["template"])?;
        let languages = value["nsis"]["customLanguageFiles"]
            .as_object_mut()
            .ok_or("Missing NSIS custom language files")?;
        for path in languages.values_mut() {
            absolutize(root, path)?;
        }
    }
    if target == "linux" {
        absolutize(root, &mut value["deb"]["desktopTemplate"])?;
        for format in ["deb", "appimage"] {
            // 0.11.8 maps source -> destination; destination stays relative.
            let files = value[format]["files"].as_object().ok_or("Missing files")?;
            let resolved = files
                .iter()
                .map(|(source, destination)| {
                    (
                        root.join(source).to_string_lossy().into_owned(),
                        destination.clone(),
                    )
                })
                .collect::<serde_json::Map<_, _>>();
            value[format]["files"] = resolved.into();
        }
    }
    Ok(value)
}

fn absolutize(root: &Path, value: &mut Value) -> Result<(), String> {
    let path = Path::new(value.as_str().ok_or("Expected path string")?);
    *value = root.join(path).to_string_lossy().into_owned().into();
    Ok(())
}

pub fn generate(root: &Path, target: &str) -> Result<PathBuf, String> {
    let folder = root.join("target/package-config");
    generate_in(root, target, &folder)
}

pub fn generate_in(root: &Path, target: &str, folder: &Path) -> Result<PathBuf, String> {
    let value = config(root, target)?;
    fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let path = folder.join(format!("{target}.json"));
    let bytes = serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())?;
    // Never overwrite a prior build's config; use a fresh build workspace.
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    file.write_all(&bytes).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Require every planned format, collect only regular files with safe names,
/// never overwrite artifacts. NSIS and both localized WiX MSIs are retained.
pub fn collect(root: &Path, target: &str) -> Result<PathBuf, String> {
    platform(target)?;
    let version = workspace_version(root)?;
    let input = root.join(format!("target/packages/{target}"));
    let required: &[&str] = if target == "linux" {
        &["AppImage", "deb", "rpm"]
    } else {
        &["exe", "msi"]
    };
    let mut files = Vec::new();
    for entry in fs::read_dir(input).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if !entry.file_type().map_err(|e| e.to_string())?.is_file() {
            continue;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !required.contains(&ext) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let has_version = [format!("_{version}_"), format!("-{version}-")]
            .iter()
            .any(|token| name.contains(token));
        if !has_version
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b" ._-+()".contains(&b))
        {
            return Err("Unsafe artifact name or stale version".into());
        }
        if entry.metadata().map_err(|e| e.to_string())?.len() == 0 {
            return Err("Empty artifact".into());
        }
        // Pinned Windows packager derives filenames from its main binary.
        // Preserve that binary for the WiX upgrade family, rename only release
        // assets. Arbitrary fixture/foreign names are not rewritten.
        let normalized = name.replace(' ', "-");
        let normalized = normalized
            .strip_prefix("mc-server-manager_")
            .map(|suffix| format!("brassmc_{suffix}"))
            .or_else(|| {
                normalized
                    .strip_prefix("mc-server-manager-")
                    .map(|suffix| format!("brassmc-{suffix}"))
            })
            .or_else(|| {
                normalized
                    .strip_prefix("MC-Server-Manager_")
                    .map(|suffix| format!("brassmc_{suffix}"))
            })
            .unwrap_or(normalized);
        let ext = ext.to_owned();
        files.push((path, normalized, ext));
    }
    for ext in required {
        if !files.iter().any(|(_, _, e)| e == ext) {
            return Err(format!("Missing required format: {ext}"));
        }
    }
    files.sort_by(|a, b| a.1.cmp(&b.1));
    if files.windows(2).any(|pair| pair[0].1 == pair[1].1) {
        return Err("Artifact name collision".into());
    }
    if target == "linux" && files.iter().filter(|(_, _, ext)| ext == "AppImage").count() != 1 {
        return Err("Expected one x86_64 AppImage".into());
    }
    if target == "windows" {
        for language in ["en-US", "ru-RU"] {
            if !files
                .iter()
                .any(|(_, name, _)| name.ends_with(&format!("_{language}.msi")))
            {
                return Err(format!("Missing localized MSI: {language}"));
            }
        }
    }
    let output = root.join(format!("target/release-assets/{target}"));
    fs::create_dir_all(output.parent().ok_or("Missing parent")?).map_err(|e| e.to_string())?;
    fs::create_dir(&output).map_err(|e| e.to_string())?;
    for (source, name, _) in &files {
        copy_new(source, &output.join(name))?;
    }
    if target == "linux" {
        let source = &files
            .iter()
            .find(|(_, _, ext)| ext == "AppImage")
            .ok_or("Missing AppImage")?
            .0;
        copy_new(source, &output.join("brassmc_amd64.AppImage"))?;
        copy_new(source, &output.join("zincmc_amd64.AppImage"))?;
        // Explicit deprecated download alias, not the primary release name.
        copy_new(source, &output.join("mc-server-manager_amd64.AppImage"))?;
    }
    for name in ["LICENSE", "README.md"] {
        copy_new(&root.join(name), &output.join(name))?;
    }
    if target == "windows" {
        copy_new(
            &root.join("packaging/windows/LICENSE_MIT"),
            &output.join("cargo-packager-LICENSE_MIT"),
        )?;
    }
    Ok(output)
}

fn copy_new(source: &Path, target: &Path) -> Result<(), String> {
    let mut input = fs::File::open(source).map_err(|e| e.to_string())?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(|e| e.to_string())?;
    std::io::copy(&mut input, &mut output).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn run(args: Vec<String>) -> Result<(), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("Missing workspace root")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    match args.as_slice() {
        [cmd] if cmd == "version" => println!("{}", workspace_version(&root)?),
        [cmd] if cmd == "packager-version" => println!("{PACKAGER_VERSION}"),
        [cmd, tag] if cmd == "tag" => validate_tag(&workspace_version(&root)?, tag)?,
        [cmd, target] if cmd == "config" => println!("{}", generate(&root, target)?.display()),
        [cmd, target, folder] if cmd == "config" => println!("{}", generate_in(&root, target, Path::new(folder))?.display()),
        [cmd, target] if cmd == "collect" => println!("{}", collect(&root, target)?.display()),
        _ => return Err("Usage: cargo run --example package -- {version|packager-version|tag TAG|config PLATFORM|collect PLATFORM}".into()),
    }
    Ok(())
}
