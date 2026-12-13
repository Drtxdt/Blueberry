//! In-place upgrade: the data root and project trust digests stay unchanged.
use crate::{config, config_store};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Backup {
    schema: u32,
    original: String,
    before: String,
    after: String,
}
fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn backup_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".v1.backup.json");
    name.into()
}
fn upgrade(bytes: &[u8]) -> Result<Vec<u8>> {
    let text = std::str::from_utf8(bytes)?;
    let body = text.trim_start_matches('\u{feff}');
    let config: config::Config = toml::from_str(body)?;
    config.validate()?;
    if config.schema_version == Some(2) {
        return Ok(bytes.to_vec());
    }
    let mut doc = body.parse::<toml_edit::DocumentMut>()?;
    config_store::set_value(&mut doc["schema_version"], toml_edit::value(2));
    let mut new = doc.to_string();
    if text.contains("\r\n") {
        new = new.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    let migrated: config::Config = toml::from_str(&new)?;
    migrated.validate()?;
    if text.starts_with('\u{feff}') {
        new.insert(0, '\u{feff}');
    }
    Ok(new.into_bytes())
}
fn save_backup(path: &Path, backup: &Backup) -> Result<()> {
    if path.try_exists()? {
        let old: Backup = serde_json::from_slice(&fs::read(path)?)?;
        ensure!(&old == backup, "已有不同版本的备份，请先将其另存到其他位置");
        return Ok(());
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer(&mut temporary, backup)?;
    temporary.flush()?;
    temporary.as_file().sync_all()?;
    temporary.persist_noclobber(path)?;
    Ok(())
}
fn change(path: &Path, rollback: bool) -> Result<()> {
    let backup = backup_path(path);
    config_store::transform(path, |original| {
        let current = original.context("没有现有配置，请先运行 config init")?;
        if rollback {
            let saved: Backup =
                serde_json::from_slice(&fs::read(&backup).context("没有可用备份")?)?;
            ensure!(
                saved.schema == 1
                    && digest(saved.original.as_bytes()) == saved.before
                    && digest(&upgrade(saved.original.as_bytes())?) == saved.after,
                "备份校验失败"
            );
            ensure!(
                digest(&current) == saved.after,
                "迁移后配置已发生变化，拒绝覆盖"
            );
            return Ok(saved.original.into_bytes());
        }
        let next = upgrade(&current)?;
        if current != next {
            save_backup(
                &backup,
                &Backup {
                    schema: 1,
                    before: digest(&current),
                    after: digest(&next),
                    original: String::from_utf8(current)?,
                },
            )?;
        }
        Ok(next)
    })?;
    Ok(())
}
pub fn run(path: Option<&Path>, opts: blueberry_cli::Migration) -> Result<u32> {
    let file = path
        .map(Path::to_owned)
        .unwrap_or_else(config::default_path);
    if opts.rollback {
        change(&file, true)?;
        println!("已按原始字节恢复 {}", file.display());
        return Ok(0);
    }
    if !file.try_exists()? {
        ensure!(
            opts.check && path.is_none(),
            "找不到配置文件 {}",
            file.display()
        );
        println!("当前使用默认配置，无需迁移。");
        return Ok(0);
    }
    let settings = config::load(Some(&file))?;
    let dir = config::specs_dir(&settings, path);
    if dir.try_exists()? {
        let report =
            crate::spec_catalog::Catalog::check_dir(&dir).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        ensure!(report.is_valid(), "自定义规格有错误，请先运行 specs check");
    }
    if path.is_none() {
        crate::hub::inspect_commands()?;
        let approvals = config::project_packs_path();
        if approvals.try_exists()? {
            let _: serde_json::Value = serde_json::from_slice(&fs::read(approvals)?)?;
        }
    }
    println!(
        "{}  v{} → v2",
        file.display(),
        settings.schema_version.unwrap_or(1)
    );
    println!("收藏、模板、规格、项目授权和启动设置沿用原目录，不改写 PowerShell 配置文件。");
    if settings.schema_version == Some(2) {
        println!("已是当前版本。");
        return Ok(0);
    }
    if opts.apply {
        change(&file, false)?;
        println!("迁移完成。备份保存在 {}", backup_path(&file).display());
    } else {
        upgrade(&fs::read(&file)?)?;
        println!("检查通过，未写入文件。使用 migrate --apply 迁移。");
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_restore_and_conflict() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("old.toml");
        let original = "\u{feff}# 配置\r\n[completion]\r\nfuzzy = false # 自定义\r\n";
        fs::write(&path, original)?;
        change(&path, false)?;
        let upgraded = fs::read(&path)?;
        let config = config::load(Some(&path))?;
        assert_eq!(config.schema_version, Some(2));
        assert!(!config.completion.fuzzy);
        change(&path, false)?;
        assert_eq!(upgraded, fs::read(&path)?);
        fs::write(&path, "# changed")?;
        assert!(change(&path, true).is_err());
        assert_eq!(fs::read(&path)?, b"# changed");
        fs::write(&path, upgraded)?;
        change(&path, true)?;
        assert_eq!(fs::read(&path)?, original.as_bytes());
        Ok(())
    }
    #[test]
    fn future_schema_is_never_overwritten() {
        assert!(upgrade(b"schema_version = 3").is_err());
    }
}
