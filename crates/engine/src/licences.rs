//! Intcad's licence texts and the third-party licences, built into every program so a single
//! downloaded executable carries them (Help ▸ About ▸ Licences, `intcad-cli licences`).
//! THIRD-PARTY-LICENSES.txt is written by `cargo xtask licences` and checked by `cargo xtask ci`.

pub const LICENSE_MIT: &str = include_str!("../../../LICENSE-MIT");
pub const LICENSE_APACHE: &str = include_str!("../../../LICENSE-APACHE");
pub const NOTICE: &str = include_str!("../../../NOTICE");
pub const THIRD_PARTY: &str = include_str!("../../../THIRD-PARTY-LICENSES.txt");

/// Everything, as one text.
pub fn all() -> String {
    let rule = "=".repeat(80);
    format!(
        "Intcad is licensed under the MIT License or the Apache License, Version 2.0, at your option.\n\n{rule}\nNOTICE\n{rule}\n\n{NOTICE}\n{rule}\nLICENSE-MIT\n{rule}\n\n{LICENSE_MIT}\n{rule}\nLICENSE-APACHE\n{rule}\n\n{LICENSE_APACHE}\n{rule}\n{THIRD_PARTY}"
    )
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    const LOCK: &str = include_str!("../../../Cargo.lock");
    const REGISTRY: &str = "registry+https://github.com/rust-lang/crates.io-index";
    const FORK_SOURCE: &str =
        "git+https://github.com/intgral-ai/solidcore?rev=16e9bd607347e0045f9f20babc3035fa6f7282d7#16e9bd607347e0045f9f20babc3035fa6f7282d7";
    const RECORD_SOURCE: &str =
        "git+https://github.com/tangency-labs/solidcore?rev=f5e8e9a29e0c9b7cf6c4040a5bc8878382b3c62f#f5e8e9a29e0c9b7cf6c4040a5bc8878382b3c62f";
    const IMAGE_CREDIT: &str = "decoding state machines from image 0.25.10 (https://github.com/image-rs/image),";
    const EPAINT_CREDIT: &str = "The unmodified font files below come from epaint_default_fonts 0.36.2";
    const EPAINT_COPYRIGHT: &str = "Ubuntu-Light.ttf: Copyright 2011 Canonical Ltd.";
    const UNICODE_LICENCE: &str = "UNICODE, INC. LICENSE AGREEMENT - DATA FILES AND SOFTWARE";
    const UNICODE_COPYRIGHT: &str = "Copyright © 1991-2018 Unicode, Inc. All rights reserved.";

    #[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
    struct NoticeRow {
        name: String,
        version: String,
        source: String,
    }

    fn parse_index_row(line: &str) -> Option<(String, String)> {
        let (identity, rest) = line.split_once("  (")?;
        if !rest.ends_with(')') {
            return None;
        }
        let (name, version) = identity.split_once(' ')?;
        if name.is_empty() || version.is_empty() || version.contains(' ') {
            return None;
        }
        Some((name.to_string(), version.to_string()))
    }

    fn lock_rows(lock: &str) -> Result<Vec<NoticeRow>, String> {
        let lock: toml::Value = toml::from_str(lock).map_err(|error| format!("Cargo.lock TOML: {error}"))?;
        let packages = lock.get("package").and_then(toml::Value::as_array).ok_or("Cargo.lock has no package table")?;
        let mut rows = Vec::new();
        for package in packages {
            let Some(source) = package.get("source").and_then(toml::Value::as_str) else {
                continue;
            };
            let name = package.get("name").and_then(toml::Value::as_str).ok_or("Cargo.lock package has no name")?;
            let version = package.get("version").and_then(toml::Value::as_str).ok_or("Cargo.lock package has no version")?;
            rows.push(NoticeRow { name: name.to_string(), version: version.to_string(), source: source.to_string() });
        }
        rows.sort();
        if let Some(pair) = rows.windows(2).find(|pair| pair[0].name == pair[1].name && pair[0].version == pair[1].version) {
            return Err(format!("duplicate Cargo.lock identity: {} {}", pair[0].name, pair[0].version));
        }
        Ok(rows)
    }

    fn notice_rows(catalogue: &str) -> Result<Vec<NoticeRow>, String> {
        let mut index = BTreeSet::new();
        let mut registry = None;
        let mut explicit: Vec<(String, String, String)> = Vec::new();
        let mut pending = None;
        for line in catalogue.lines() {
            if let Some((name, version)) = parse_index_row(line) {
                if !index.insert((name, version)) {
                    return Err(format!("duplicate notice index identity: {line}"));
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix("Registry packages (") {
                let (_, source) = rest.split_once("): ").ok_or("registry source row has no source separator")?;
                if registry.replace(source.to_string()).is_some() {
                    return Err("duplicate registry source row".to_string());
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix("Package identity: ") {
                let (name, version) = rest.split_once(' ').ok_or("package identity row has no name/version separator")?;
                if pending.replace((name.to_string(), version.to_string())).is_some() {
                    return Err("package identity row without its source".to_string());
                }
                continue;
            }
            if let Some(source) = line.strip_prefix("Source: ") {
                if let Some((name, version)) = pending.take() {
                    explicit.push((name, version, source.to_string()));
                }
                continue;
            }
            if let Some((identity, source)) = line.split_once(": ") {
                if (source.starts_with("git+") || source.starts_with("registry+"))
                    && let Some((name, version)) = identity.split_once(' ')
                {
                    explicit.push((name.to_string(), version.to_string(), source.to_string()));
                }
            }
        }
        if pending.is_some() {
            return Err("package identity row without its source".to_string());
        }
        let registry = registry.ok_or("missing registry source row")?;
        let mut sources = BTreeMap::new();
        let mut git_sources = BTreeSet::new();
        for (name, version, source) in explicit {
            if !index.contains(&(name.clone(), version.clone())) {
                return Err(format!("source row has no index identity: {name} {version}"));
            }
            if source.starts_with("git+") && !git_sources.insert(source.clone()) {
                return Err(format!("duplicate Git source row: {source}"));
            }
            if sources.insert((name.clone(), version.clone()), source).is_some() {
                return Err(format!("duplicate source row: {name} {version}"));
            }
        }
        let mut rows = Vec::new();
        for (name, version) in index {
            let source = sources.remove(&(name.clone(), version.clone())).unwrap_or_else(|| registry.clone());
            rows.push(NoticeRow { name, version, source });
        }
        if let Some((name, version)) = sources.into_keys().next() {
            return Err(format!("source row has no index identity: {name} {version}"));
        }
        Ok(rows)
    }

    fn validate_notice_rows(catalogue: &str, lock: &str) -> Result<(), String> {
        let expected = lock_rows(lock)?;
        let actual = notice_rows(catalogue)?;
        let mut mismatches = Vec::new();
        for row in &expected {
            let matches: Vec<_> = actual.iter().filter(|candidate| candidate.name == row.name && candidate.version == row.version).collect();
            match matches.as_slice() {
                [] => mismatches.push(format!("missing {} {} {}", row.name, row.version, row.source)),
                [candidate] if candidate.source != row.source => {
                    mismatches.push(format!("source mismatch for {} {}: expected {}; found {}", row.name, row.version, row.source, candidate.source))
                }
                [_] => {}
                duplicates => mismatches.push(format!("duplicate notice identities for {} {}: {}", row.name, row.version, duplicates.len())),
            }
        }
        if mismatches.is_empty() { Ok(()) } else { Err(format!("notice tuples do not match Cargo.lock: {mismatches:?}")) }
    }

    fn validate_embedded_credits(notice: &str, third_party: &str) -> Result<(), String> {
        for (label, text, required) in [
            ("image", IMAGE_CREDIT, notice),
            ("epaint", EPAINT_CREDIT, notice),
            ("epaint copyright", EPAINT_COPYRIGHT, notice),
            ("Unicode licence", UNICODE_LICENCE, third_party),
            ("Unicode copyright", UNICODE_COPYRIGHT, third_party),
        ] {
            if !required.contains(text) {
                return Err(format!("missing {label} credit text: {text}"));
            }
        }
        Ok(())
    }

    #[test]
    fn the_licences_are_built_in() {
        assert!(super::LICENSE_MIT.contains("MIT License") && super::LICENSE_APACHE.contains("Apache License"));
        // These non-lock notices are retained for the embedded/legacy workspace text.
        assert!(super::THIRD_PARTY.contains("wgpu") && super::THIRD_PARTY.contains("egui"));
        validate_embedded_credits(super::NOTICE, super::THIRD_PARTY).expect("embedded credits");
        assert!(super::all().contains("NOTICE"));
    }

    #[test]
    fn every_locked_package_has_an_exact_notice_tuple() {
        validate_notice_rows(super::THIRD_PARTY, LOCK).expect("notice tuples must match Cargo.lock");
        let rows = lock_rows(LOCK).expect("Cargo.lock rows");
        assert_eq!(rows.len(), 169, "external package identities");
        assert_eq!(rows.iter().filter(|row| row.source == REGISTRY).count(), 167, "registry packages");
        assert_eq!(rows.iter().filter(|row| row.source == FORK_SOURCE || row.source == RECORD_SOURCE).count(), 2, "Git pins");
    }

    #[test]
    fn swapped_git_sources_are_rejected() {
        assert!(super::THIRD_PARTY.contains(FORK_SOURCE) && super::THIRD_PARTY.contains(RECORD_SOURCE));
        let swapped = super::THIRD_PARTY
            .replace(FORK_SOURCE, "__INT1501_FORK__")
            .replace(RECORD_SOURCE, FORK_SOURCE)
            .replace("__INT1501_FORK__", RECORD_SOURCE);
        assert!(validate_notice_rows(&swapped, LOCK).is_err());
    }

    #[test]
    fn duplicate_identity_or_source_rows_are_rejected() {
        let first_index = super::THIRD_PARTY.lines().find(|line| parse_index_row(line).is_some()).expect("an index row");
        let duplicated_index = super::THIRD_PARTY.replacen(first_index, &format!("{first_index}\n{first_index}"), 1);
        assert!(validate_notice_rows(&duplicated_index, LOCK).is_err());

        let git_row = format!("solidcore 1.0.1: {FORK_SOURCE}");
        let duplicated_source = super::THIRD_PARTY.replacen(&git_row, &format!("{git_row}\n{git_row}"), 1);
        assert!(validate_notice_rows(&duplicated_source, LOCK).is_err());
    }

    #[test]
    fn missing_image_credit_is_rejected() {
        assert!(super::NOTICE.contains(IMAGE_CREDIT));
        let missing = super::NOTICE.replace(IMAGE_CREDIT, "");
        assert!(validate_embedded_credits(&missing, super::THIRD_PARTY).is_err());
    }

    #[test]
    fn missing_epaint_credit_is_rejected() {
        assert!(super::NOTICE.contains(EPAINT_CREDIT));
        assert!(super::NOTICE.contains(EPAINT_COPYRIGHT));
        let missing = super::NOTICE.replace(EPAINT_CREDIT, "").replace(EPAINT_COPYRIGHT, "");
        assert!(validate_embedded_credits(&missing, super::THIRD_PARTY).is_err());
    }

    #[test]
    fn missing_unicode_credit_is_rejected_without_the_index() {
        assert!(super::THIRD_PARTY.contains(UNICODE_LICENCE));
        assert!(super::THIRD_PARTY.contains(UNICODE_COPYRIGHT));
        let missing = super::THIRD_PARTY.replace(UNICODE_LICENCE, "").replace(UNICODE_COPYRIGHT, "");
        assert!(missing.contains("regex-syntax 0.8.11  (MIT OR Apache-2.0)"), "the index row is still present");
        assert!(validate_embedded_credits(super::NOTICE, &missing).is_err());
    }
}
