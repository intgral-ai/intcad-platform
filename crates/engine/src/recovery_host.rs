//! Host-side recovery folder policy.
//!
//! The recovery storage in [`crate::recovery`] takes an explicit folder. This module is the
//! temporary compatibility adapter that resolves the default folder and adopts pre-rename
//! folders, keeping the desktop/CLI/MCP discovery policy out of storage until the real hosts can
//! be wired. The public [`crate::recovery::default_dir`] and [`crate::recovery::data_dir`]
//! wrappers forward here; their `cfg(test)` isolation stays with the wrapper.

use std::path::{Path, PathBuf};

/// The recovery folder: `SOLIDCRAFT_RECOVERY_DIR`, else the platform's per-user data folder.
/// Spelled with long names (`vfs::long_names`): an agent's commands reach it by this path, and
/// short (8.3) names are refused there.
pub(crate) fn recovery_dir() -> Option<PathBuf> {
    use solidcraft_io::vfs::long_names;
    if let Some(d) = solidcraft_geom::env::var_os("RECOVERY_DIR").filter(|d| !d.is_empty()) {
        // An explicit override bypasses adoption: its folder is the user's own choice.
        return Some(long_names(Path::new(&d)));
    }
    let env = |k: &str| std::env::var_os(k).filter(|d| !d.is_empty()).map(PathBuf::from);
    let root = if cfg!(windows) {
        env("LOCALAPPDATA")?
    } else if cfg!(target_os = "macos") {
        env("HOME")?.join("Library/Application Support")
    } else {
        env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local/share")))?
    };
    let (dir, legacy) = dirs_under(&long_names(&root), cfg!(windows) || cfg!(target_os = "macos"));
    // Compatibility shim (docs/compatibility.md): autosaves made before the rename (or, in the
    // Flatpak sandbox, under an earlier app id) are copied to the new folder on first launch; the
    // old folder is left as it was.
    for old in solidcraft_io::legacy_flatpak_paths(&dir).into_iter().chain([legacy]) {
        if let Err(e) = solidcraft_io::adopt_legacy_dir(&dir, &old) {
            log::warn!("recovery: could not copy {} to {}: {e}", old.display(), dir.display());
        }
    }
    Some(dir)
}

/// Intcad's per-user data folder (the recovery folder's parent unless
/// `SOLIDCRAFT_RECOVERY_DIR` moves that): `%LOCALAPPDATA%\Intcad`,
/// `~/Library/Application Support/Intcad`, or `$XDG_DATA_HOME/intcad`
/// (`~/.local/share/intcad`).
pub(crate) fn data_dir() -> Option<PathBuf> {
    let env = |k: &str| std::env::var_os(k).filter(|d| !d.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        Some(env("LOCALAPPDATA")?.join("Intcad"))
    } else if cfg!(target_os = "macos") {
        Some(env("HOME")?.join("Library/Application Support/Intcad"))
    } else {
        Some(env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local/share")))?.join("intcad"))
    }
}

/// The recovery folder under the per-user data `root`, and the folder pre-rename releases used.
/// Windows and macOS name the app's folder in title case, other systems in lower case. The folder
/// upstream SolidCraft uses is deliberately not the earlier one: beside an upstream install its
/// autosaves are another product's unsaved work, and Intcad does not offer to recover them.
fn dirs_under(root: &Path, title_case: bool) -> (PathBuf, PathBuf) {
    let (name, legacy) = if title_case { ("Intcad", "SolveCraft") } else { ("intcad", "solvecraft") };
    (root.join(name).join("recovery"), root.join(legacy).join("recovery"))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// One child probe's answer: the adapter's recovery and data folders.
    struct Probe {
        recovery: Option<PathBuf>,
        data: Option<PathBuf>,
    }

    /// A child run before its answer is interpreted, for refusal checks.
    struct RawProbe {
        success: bool,
        stdout: String,
        stderr: String,
    }

    /// Removes the fixture root even when an assertion fails.
    struct Fixture {
        root: PathBuf,
    }

    impl Fixture {
        fn new(tag: &str) -> Self {
            let root = solidcraft_io::vfs::temp_dir().join(format!(
                "solidcraft-recovery-host-{tag}-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).unwrap();
            Self { root }
        }

        fn path(&self) -> &Path {
            &self.root
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    static SEQ: AtomicU64 = AtomicU64::new(0);

    /// The parent's canonical temporary base, passed to the child explicitly: the child clears its
    /// environment, so it must not derive this from its own (possibly different) temp settings.
    fn temp_base() -> PathBuf {
        let base = solidcraft_io::vfs::temp_dir();
        fs::create_dir_all(&base).unwrap();
        fs::canonicalize(&base).unwrap()
    }

    /// macOS moves `HOME`'s data under `Library/Application Support`; other systems use the value
    /// itself. The value and the root where siblings live are separate.
    fn data_root_from_home(value: &Path, macos: bool) -> PathBuf {
        if macos { value.join("Library").join("Application Support") } else { value.to_path_buf() }
    }

    /// The platform's normal environment value, its data root, data folder and recovery folder.
    struct NormalBase {
        env_key: &'static str,
        env_value: PathBuf,
        data_root: PathBuf,
        data: PathBuf,
        recovery: PathBuf,
    }

    impl NormalBase {
        fn from(fixture: &Fixture) -> Self {
            let root = fixture.path();
            let (env_key, env_value, macos) = if cfg!(windows) {
                ("LOCALAPPDATA", root.join("localappdata"), false)
            } else if cfg!(target_os = "macos") {
                ("HOME", root.join("home"), true)
            } else {
                ("XDG_DATA_HOME", root.join("xdg"), false)
            };
            let data_root = data_root_from_home(&env_value, macos);
            let name = if cfg!(windows) || cfg!(target_os = "macos") { "Intcad" } else { "intcad" };
            let data = data_root.join(name);
            Self { env_key, env_value, data_root, recovery: data.join("recovery"), data }
        }

        fn title_case(&self) -> bool {
            cfg!(windows) || cfg!(target_os = "macos")
        }

        fn legacy_sibling(&self) -> PathBuf {
            self.data_root.join(if self.title_case() { "SolveCraft" } else { "solvecraft" }).join("recovery")
        }

        fn standalone_solidcraft(&self) -> PathBuf {
            self.data_root.join(if self.title_case() { "SolidCraft" } else { "solidcraft" }).join("recovery")
        }
    }

    fn run_child(root: &Path, envs: &[(&str, &OsStr)]) -> RawProbe {
        // A forked child briefly duplicates descriptors before exec; keep autosaver tests from
        // observing a just-dropped lock while a probe child is starting.
        let _one_at_a_time = crate::recovery::AUTOSAVE_TEST_LOCK.lock().unwrap();
        let home = root.join("home");
        fs::create_dir_all(&home).unwrap();
        let temp = temp_base();
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.arg("--ignored").arg("--exact").arg("recovery_host::tests::isolated_adapter_probe").arg("--nocapture");
        // The test runner's environment is never changed: the child gets exactly what its
        // fixture needs, so every value and every absence is explicit. Both the fixture root and
        // the temp base come from the parent; no inherited setting or output path is trusted.
        cmd.env_clear();
        cmd.env("HOME", &home);
        cmd.env("INT1501_RECOVERY_HOST_PROBE_ROOT", root);
        cmd.env("INT1501_RECOVERY_HOST_PROBE_TEMP", &temp);
        for (key, value) in envs {
            cmd.env(key, value);
        }
        let output = cmd.output().unwrap();
        RawProbe {
            success: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    fn run_probe(root: &Path, envs: &[(&str, &OsStr)]) -> Probe {
        let raw = run_child(root, envs);
        assert!(raw.success, "child probe failed; stdout: {}; stderr: {}", raw.stdout, raw.stderr);
        let mut recovery = None;
        let mut data = None;
        for line in raw.stdout.lines() {
            if let Some(rest) = line.strip_prefix("recovery=") {
                recovery = decode(rest);
            } else if let Some(rest) = line.strip_prefix("data=") {
                data = decode(rest);
            }
        }
        assert!(raw.stdout.contains("recovery=") && raw.stdout.contains("data="), "incomplete probe answer: {:?}", raw.stdout);
        Probe { recovery, data }
    }

    fn encode(path: Option<&Path>) -> String {
        path.map_or_else(|| "none".to_string(), |p| hex_bytes(&path_bytes(p)))
    }

    #[cfg(unix)]
    fn path_bytes(path: &Path) -> Vec<u8> {
        use std::os::unix::ffi::OsStrExt;

        path.as_os_str().as_bytes().to_vec()
    }

    #[cfg(not(unix))]
    fn path_bytes(path: &Path) -> Vec<u8> {
        path.to_string_lossy().as_bytes().to_vec()
    }

    #[cfg(unix)]
    fn path_from_bytes(bytes: Vec<u8>) -> Option<PathBuf> {
        use std::os::unix::ffi::OsStringExt;

        Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
    }

    #[cfg(not(unix))]
    fn path_from_bytes(bytes: Vec<u8>) -> Option<PathBuf> {
        Some(PathBuf::from(String::from_utf8_lossy(&bytes).into_owned()))
    }

    fn hex_bytes(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn decode(text: &str) -> Option<PathBuf> {
        if text == "none" {
            return None;
        }
        let (pairs, rest) = text.as_bytes().as_chunks::<2>();
        if !rest.is_empty() {
            return None;
        }
        let mut bytes = Vec::with_capacity(pairs.len());
        for pair in pairs {
            let Ok(byte) = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16) else { return None };
            bytes.push(byte);
        }
        path_from_bytes(bytes)
    }

    fn active_base(home: &Path) -> Option<PathBuf> {
        if cfg!(windows) {
            std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()).map(PathBuf::from)
        } else if cfg!(target_os = "macos") {
            Some(data_root_from_home(home, true))
        } else {
            Some(std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map_or_else(|| home.join(".local/share"), PathBuf::from))
        }
    }

    fn canonical_ancestor(path: &Path) -> Option<PathBuf> {
        let mut at = path;
        loop {
            if let Ok(full) = fs::canonicalize(at) {
                return Some(full);
            }
            at = at.parent()?;
        }
    }

    /// Whether `path` is beneath the fixture root even when it does not exist yet. Existing
    /// ancestors must resolve inside the canonical root, and a symlink anywhere after the root
    /// must not leave it.
    fn contained(path: &Path, root: &Path, root_canonical: &Path) -> bool {
        let Ok(relative) = path.strip_prefix(root) else { return false };
        if relative.components().any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::RootDir)) {
            return false;
        }
        let mut prefix = root.to_path_buf();
        for component in relative.components() {
            prefix.push(component);
            let Ok(meta) = fs::symlink_metadata(&prefix) else { break };
            if meta.file_type().is_symlink() {
                let Ok(target) = fs::canonicalize(&prefix) else { return false };
                if !target.starts_with(root_canonical) {
                    return false;
                }
            }
        }
        canonical_ancestor(path).is_some_and(|full| full.starts_with(root_canonical))
    }

    /// Launched only by the isolated probes with the parent's fixture root and temp base. It
    /// prints to stdout, never to an inherited path, and validates the whole effective
    /// environment (including adoption sources) against the fixture before calling the resolver.
    #[test]
    #[ignore = "launched only by the isolated recovery_host probes"]
    fn isolated_adapter_probe() {
        let Some(root) = std::env::var_os("INT1501_RECOVERY_HOST_PROBE_ROOT") else { return };
        let Some(temp) = std::env::var_os("INT1501_RECOVERY_HOST_PROBE_TEMP") else { return };
        let Some(home) = std::env::var_os("HOME") else { return };
        let root = PathBuf::from(root);
        let temp = PathBuf::from(temp);
        let home = PathBuf::from(home);
        let Some(name) = root.file_name().and_then(OsStr::to_str) else { return };
        if !name.starts_with("solidcraft-recovery-host-") || !root.is_dir() {
            return;
        }
        let (Ok(root_canonical), Ok(temp_canonical)) = (fs::canonicalize(&root), fs::canonicalize(&temp)) else { return };
        if !root_canonical.starts_with(&temp_canonical) {
            return;
        }
        if !contained(&home, &root, &root_canonical) {
            return;
        }
        let Some(base) = active_base(&home) else { return };
        if !contained(&base, &root, &root_canonical) {
            return;
        }
        let title_case = cfg!(windows) || cfg!(target_os = "macos");
        if !contained(&base.join(if title_case { "Intcad" } else { "intcad" }), &root, &root_canonical) {
            return;
        }
        if let Some(d) = solidcraft_geom::env::var_os("RECOVERY_DIR").filter(|d| !d.is_empty()) {
            let override_dir = PathBuf::from(d);
            if !contained(&override_dir, &root, &root_canonical) {
                return;
            }
        }
        let (dir, legacy) = super::dirs_under(&base, title_case);
        if !contained(&dir, &root, &root_canonical) || !contained(&legacy, &root, &root_canonical) {
            return;
        }
        for old in solidcraft_io::legacy_flatpak_paths(&dir).into_iter().chain([legacy]) {
            if !contained(&old, &root, &root_canonical) {
                return;
            }
        }
        let recovery = super::recovery_dir();
        let data = super::data_dir();
        println!("recovery={}", encode(recovery.as_deref()));
        println!("data={}", encode(data.as_deref()));
    }

    /// Regular file bytes, directories and other entries, with no silently skipped errors.
    #[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
    enum TreeEntry {
        Dir(PathBuf),
        File(PathBuf, Vec<u8>),
        Other(PathBuf),
    }

    fn read_tree(dir: &Path) -> Vec<TreeEntry> {
        let mut out = Vec::new();
        collect_tree(dir, &mut out);
        out.sort();
        out
    }

    fn collect_tree(dir: &Path, out: &mut Vec<TreeEntry>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                out.push(TreeEntry::Dir(path.clone()));
                collect_tree(&path, out);
            } else if kind.is_file() {
                out.push(TreeEntry::File(path.clone(), fs::read(&path).unwrap()));
            } else {
                out.push(TreeEntry::Other(path));
            }
        }
    }

    fn write_sentinel(dir: &Path, name: &str, text: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join(name), text).unwrap();
    }

    /// A nonempty current key wins; an absent current key uses legacy; an empty current key
    /// ignores legacy, adopts the eligible SolveCraft sibling and falls back to the normal folder.
    #[test]
    fn current_key_precedence_and_empty_fall_back() {
        let fixture = Fixture::new("precedence");
        let base = NormalBase::from(&fixture);
        let current = fixture.path().join("current-recovery");
        let legacy = fixture.path().join("legacy-recovery");
        let probe = run_probe(
            fixture.path(),
            &[
                (base.env_key, base.env_value.as_os_str()),
                ("SOLIDCRAFT_RECOVERY_DIR", current.as_os_str()),
                ("SOLVECRAFT_RECOVERY_DIR", legacy.as_os_str()),
            ],
        );
        assert_eq!(probe.recovery.as_deref(), Some(solidcraft_io::vfs::long_names(&current).as_path()), "current nonempty beats legacy");
        assert_eq!(probe.data.as_deref(), Some(base.data.as_path()), "data folder ignores the override");

        let fixture = Fixture::new("legacy-only");
        let base = NormalBase::from(&fixture);
        let legacy = fixture.path().join("legacy-recovery");
        let probe = run_probe(fixture.path(), &[(base.env_key, base.env_value.as_os_str()), ("SOLVECRAFT_RECOVERY_DIR", legacy.as_os_str())]);
        assert_eq!(probe.recovery.as_deref(), Some(solidcraft_io::vfs::long_names(&legacy).as_path()), "absent current uses legacy");
        assert_eq!(probe.data.as_deref(), Some(base.data.as_path()));

        let fixture = Fixture::new("empty-current");
        let base = NormalBase::from(&fixture);
        let legacy = fixture.path().join("legacy-recovery");
        let sibling = base.legacy_sibling();
        write_sentinel(&sibling, "sibling.txt", "sibling adopted");
        write_sentinel(&legacy, "override.txt", "override ignored");
        let sibling_before = read_tree(&sibling);
        let legacy_before = read_tree(&legacy);
        let probe = run_probe(
            fixture.path(),
            &[
                (base.env_key, base.env_value.as_os_str()),
                ("SOLIDCRAFT_RECOVERY_DIR", OsStr::new("")),
                ("SOLVECRAFT_RECOVERY_DIR", legacy.as_os_str()),
            ],
        );
        assert_eq!(probe.recovery.as_deref(), Some(base.recovery.as_path()), "empty current ignores legacy and uses the normal folder");
        assert_eq!(fs::read_to_string(base.recovery.join("sibling.txt")).unwrap(), "sibling adopted", "the eligible sibling is adopted");
        assert!(!base.recovery.join("override.txt").exists(), "the legacy override folder is not adopted");
        assert_eq!(read_tree(&sibling), sibling_before, "the adopted sibling is unchanged");
        assert_eq!(read_tree(&legacy), legacy_before, "the legacy override folder is unchanged");
        assert_eq!(probe.data.as_deref(), Some(base.data.as_path()));
    }

    /// A nonempty current path that is not valid UTF-8 keeps every byte.
    #[cfg(unix)]
    #[test]
    fn non_utf8_current_path_keeps_its_bytes() {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};

        let fixture = Fixture::new("non-utf8");
        let mut bytes = fixture.path().as_os_str().as_bytes().to_vec();
        bytes.extend_from_slice(b"/recovery-\xff-not-utf8");
        let current = std::ffi::OsString::from_vec(bytes.clone());
        let legacy = fixture.path().join("legacy-recovery");
        let probe = run_probe(fixture.path(), &[("SOLIDCRAFT_RECOVERY_DIR", &current), ("SOLVECRAFT_RECOVERY_DIR", legacy.as_os_str())]);
        assert_eq!(encode(probe.recovery.as_deref()), hex_bytes(&bytes), "the current OsString path is preserved, not dropped or lossily decoded");
        assert_ne!(probe.recovery.as_deref(), Some(legacy.as_path()));
    }

    /// An explicit override resolves before any legacy work: the normal folder is not created,
    /// the legacy folder is untouched, and `data_dir` still names the normal data folder.
    #[test]
    fn explicit_override_bypasses_adoption_and_keeps_data_dir() {
        let fixture = Fixture::new("override");
        let base = NormalBase::from(&fixture);
        let sibling = base.legacy_sibling();
        write_sentinel(&sibling, "sibling.txt", "sibling");
        let before = read_tree(&base.data_root);
        let override_dir = fixture.path().join("override-recovery");

        let probe = run_probe(fixture.path(), &[(base.env_key, base.env_value.as_os_str()), ("SOLIDCRAFT_RECOVERY_DIR", override_dir.as_os_str())]);
        assert_eq!(probe.recovery.as_deref(), Some(solidcraft_io::vfs::long_names(&override_dir).as_path()));
        assert_eq!(probe.data.as_deref(), Some(base.data.as_path()));
        assert!(!base.recovery.exists(), "the override returns before the normal folder is created or adopted");
        assert_eq!(read_tree(&base.data_root), before, "the eligible legacy folder is as it was");
    }

    /// Standalone SolidCraft is another product's data, not an eligible source: the resolver
    /// adopts nothing, leaves the destination absent and changes no source byte.
    #[test]
    fn standalone_solidcraft_is_not_adopted_through_the_resolver() {
        let fixture = Fixture::new("standalone");
        let base = NormalBase::from(&fixture);
        let standalone = base.standalone_solidcraft();
        write_sentinel(&standalone, "upstream.txt", "upstream part");
        let before = read_tree(&standalone);
        let probe = run_probe(fixture.path(), &[(base.env_key, base.env_value.as_os_str())]);
        assert_eq!(probe.recovery.as_deref(), Some(base.recovery.as_path()));
        assert!(!base.recovery.exists(), "a standalone SolidCraft folder offers nothing to recover");
        assert_eq!(read_tree(&standalone), before, "the standalone installation is unchanged");
        assert_eq!(probe.data.as_deref(), Some(base.data.as_path()));
    }

    /// macOS's data root is `HOME/Library/Application Support`, separate from the `HOME` value
    /// used to find it. This asserts construction rules on Linux; it is not native execution.
    #[test]
    fn macos_application_support_rules_are_constructed_synthetically() {
        let home = Path::new("/Users/example");
        let root = data_root_from_home(home, true);
        assert_eq!(root, Path::new("/Users/example/Library/Application Support"));
        let (dir, legacy) = super::dirs_under(&root, true);
        assert_eq!(dir, Path::new("/Users/example/Library/Application Support/Intcad/recovery"));
        assert_eq!(legacy, Path::new("/Users/example/Library/Application Support/SolveCraft/recovery"));
        assert_eq!(data_root_from_home(home, false), home, "Linux uses the value itself");
    }

    /// A child launched with a valid fixture root and HOME but an effective base outside the
    /// fixture must do nothing and call no resolver.
    #[test]
    fn probe_refuses_an_effective_base_outside_the_fixture() {
        let fixture = Fixture::new("outside-base");
        let base = NormalBase::from(&fixture);
        let outside = fixture.path().parent().unwrap().join(format!(
            "solidcraft-recovery-host-outside-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let raw = run_child(fixture.path(), &[(base.env_key, outside.as_os_str())]);
        assert!(raw.success, "stdout: {}; stderr: {}", raw.stdout, raw.stderr);
        assert!(
            !raw.stdout.lines().any(|line| line.starts_with("recovery=") || line.starts_with("data=")),
            "an outside base must not reach the resolver: {:?}",
            raw.stdout
        );
    }

    /// A symlink inside the fixture that leaves it is refused even when the target exists.
    #[cfg(target_os = "linux")]
    #[test]
    fn probe_refuses_a_symlinked_base_outside_the_fixture() {
        use std::os::unix::fs::symlink;

        let fixture = Fixture::new("symlink-escape");
        let target = Fixture::new("symlink-target");
        let link = fixture.path().join("xdg-link");
        symlink(target.path(), &link).unwrap();
        let outside = link.join("data");
        let raw = run_child(fixture.path(), &[("XDG_DATA_HOME", outside.as_os_str())]);
        assert!(raw.success, "stdout: {}; stderr: {}", raw.stdout, raw.stderr);
        assert!(
            !raw.stdout.lines().any(|line| line.starts_with("recovery=") || line.starts_with("data=")),
            "a symlinked base must not reach the resolver: {:?}",
            raw.stdout
        );
    }

    #[cfg(target_os = "linux")]
    fn flatpak_fixture(tag: &str) -> (Fixture, PathBuf, PathBuf, PathBuf, PathBuf, PathBuf) {
        let fixture = Fixture::new(tag);
        let home = fixture.path().join("home");
        let ours = home.join(".var/app/ai.intgral.intcad");
        let xdg = ours.join("data");
        let dest = xdg.join("intcad/recovery");
        let twin_new = home.join(".var/app/ai.storyteller.solidcraft/data/intcad/recovery");
        let twin_old = home.join(".var/app/ai.storyteller.solvecraft/data/intcad/recovery");
        let sibling = xdg.join("solvecraft/recovery");
        let independent = home.join(".local/share/solidcraft/recovery");
        (fixture, dest, twin_new, twin_old, sibling, independent)
    }

    #[cfg(target_os = "linux")]
    fn flatpak_envs(xdg: &Path) -> [(&'static str, &OsStr); 2] {
        [("XDG_DATA_HOME", xdg.as_os_str()), ("FLATPAK_ID", OsStr::new("ai.intgral.intcad"))]
    }

    /// Under a synthetic Flatpak home the newest former app id wins, then the older twin, then
    /// the SolveCraft sibling. Sources merge into nothing: first twin only, and their bytes stay.
    #[cfg(target_os = "linux")]
    #[test]
    fn flatpak_twins_win_in_order_then_solvecraft_sibling() {
        let (fixture, dest, twin_new, twin_old, sibling, independent) = flatpak_fixture("flatpak-all");
        write_sentinel(&twin_new, "new.txt", "new twin");
        write_sentinel(&twin_old, "old.txt", "old twin");
        write_sentinel(&sibling, "sibling.txt", "sibling");
        write_sentinel(&independent, "upstream.txt", "independent upstream");
        let sources_before = [read_tree(&twin_new), read_tree(&twin_old), read_tree(&sibling), read_tree(&independent)];
        let xdg = dest.parent().and_then(Path::parent).unwrap().to_path_buf();

        let probe = run_probe(fixture.path(), &flatpak_envs(&xdg));
        assert_eq!(probe.recovery.as_deref(), Some(dest.as_path()));
        assert_eq!(fs::read_to_string(dest.join("new.txt")).unwrap(), "new twin", "the newest former app id wins");
        assert_eq!(read_tree(&dest), [TreeEntry::File(dest.join("new.txt"), b"new twin".to_vec())], "sources are never merged");
        let sources_after = [read_tree(&twin_new), read_tree(&twin_old), read_tree(&sibling), read_tree(&independent)];
        assert_eq!(sources_after, sources_before, "copying leaves every source and the independent SolidCraft folder as it was");

        // A later launch sees the destination and copies nothing new, changing neither side.
        write_sentinel(&twin_new, "later.txt", "later");
        let dest_before = read_tree(&dest);
        let sources_before = [read_tree(&twin_new), read_tree(&twin_old), read_tree(&sibling), read_tree(&independent)];
        let probe = run_probe(fixture.path(), &flatpak_envs(&xdg));
        assert_eq!(probe.recovery.as_deref(), Some(dest.as_path()));
        assert_eq!(read_tree(&dest), dest_before, "a second call makes no copy");
        assert_eq!([read_tree(&twin_new), read_tree(&twin_old), read_tree(&sibling), read_tree(&independent)], sources_before);

        // First twin missing: the next twin wins.
        let (fixture, dest, _twin_new, twin_old, sibling, independent) = flatpak_fixture("flatpak-second");
        write_sentinel(&twin_old, "old.txt", "old twin");
        write_sentinel(&sibling, "sibling.txt", "sibling");
        write_sentinel(&independent, "upstream.txt", "independent upstream");
        let before = [read_tree(&twin_old), read_tree(&sibling), read_tree(&independent)];
        let xdg = dest.parent().and_then(Path::parent).unwrap().to_path_buf();
        let probe = run_probe(fixture.path(), &flatpak_envs(&xdg));
        assert_eq!(probe.recovery.as_deref(), Some(dest.as_path()));
        assert_eq!(fs::read_to_string(dest.join("old.txt")).unwrap(), "old twin", "the older twin is next");
        assert_eq!(read_tree(&dest), [TreeEntry::File(dest.join("old.txt"), b"old twin".to_vec())]);
        assert_eq!([read_tree(&twin_old), read_tree(&sibling), read_tree(&independent)], before);

        // Both twins absent: the SolveCraft sibling is last.
        let (fixture, dest, _twin_new, _twin_old, sibling, independent) = flatpak_fixture("flatpak-sibling");
        write_sentinel(&sibling, "sibling.txt", "sibling");
        write_sentinel(&independent, "upstream.txt", "independent upstream");
        let before = [read_tree(&sibling), read_tree(&independent)];
        let xdg = dest.parent().and_then(Path::parent).unwrap().to_path_buf();
        let probe = run_probe(fixture.path(), &flatpak_envs(&xdg));
        assert_eq!(probe.recovery.as_deref(), Some(dest.as_path()));
        assert_eq!(fs::read_to_string(dest.join("sibling.txt")).unwrap(), "sibling");
        assert_eq!(read_tree(&dest), [TreeEntry::File(dest.join("sibling.txt"), b"sibling".to_vec())]);
        assert_eq!([read_tree(&sibling), read_tree(&independent)], before);

        // An existing destination, even an empty one, blocks adoption and changes neither side.
        let (fixture, dest, twin_new, twin_old, sibling, independent) = flatpak_fixture("flatpak-existing");
        write_sentinel(&twin_new, "new.txt", "new twin");
        write_sentinel(&twin_old, "old.txt", "old twin");
        write_sentinel(&sibling, "sibling.txt", "sibling");
        write_sentinel(&independent, "upstream.txt", "independent upstream");
        fs::create_dir_all(&dest).unwrap();
        let dest_before = read_tree(&dest);
        let sources_before = [read_tree(&twin_new), read_tree(&twin_old), read_tree(&sibling), read_tree(&independent)];
        let xdg = dest.parent().and_then(Path::parent).unwrap().to_path_buf();
        let probe = run_probe(fixture.path(), &flatpak_envs(&xdg));
        assert_eq!(probe.recovery.as_deref(), Some(dest.as_path()));
        assert_eq!(read_tree(&dest), dest_before, "an existing empty destination receives nothing");
        assert_eq!([read_tree(&twin_new), read_tree(&twin_old), read_tree(&sibling), read_tree(&independent)], sources_before);
    }

    /// The per-user folder names are title case on Windows and macOS, lower case elsewhere.
    #[test]
    fn recovery_dirs_and_their_legacy_names() {
        let (dir, legacy) = super::dirs_under(Path::new("/data"), false);
        assert_eq!((dir.as_path(), legacy.as_path()), (Path::new("/data/intcad/recovery"), Path::new("/data/solvecraft/recovery")));
        let (dir, legacy) = super::dirs_under(Path::new("/data"), true);
        assert_eq!((dir.as_path(), legacy.as_path()), (Path::new("/data/Intcad/recovery"), Path::new("/data/SolveCraft/recovery")));
    }

    /// A machine may have a `SolidCraft` data folder only because upstream SolidCraft is
    /// installed. Its autosave is not copied, Intcad offers nothing to recover, and upstream's
    /// files stay as they were.
    #[test]
    fn an_upstream_solidcraft_autosave_is_not_adopted() {
        use crate::recovery::{Entry, orphans};

        for title_case in [true, false] {
            let fixture = Fixture::new(if title_case { "upstream-title" } else { "upstream-lower" });
            let root = fixture.path();
            let upstream = root.join(if title_case { "SolidCraft" } else { "solidcraft" });
            let entry = Entry { id: "a".into(), path: None, name: "Upstream part".into(), saved_at: 1, features: 3 };
            let files = [
                ("recovery/a.json".to_string(), serde_json::to_string(&entry).unwrap()),
                ("recovery/a.sc".to_string(), "unsaved".to_string()),
                ("control/7878.token".to_string(), "secret".to_string()),
                ("graphics.json".to_string(), r#"{"msaa":8}"#.to_string()),
            ];
            for (name, text) in &files {
                let path = upstream.join(name);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
            assert_eq!(orphans(&upstream.join("recovery")).len(), 1, "the fixture is an autosave upstream would offer");
            let (ours, legacy) = super::dirs_under(root, title_case);
            assert!(!legacy.starts_with(&upstream), "{legacy:?}");
            assert!(!solidcraft_io::adopt_legacy_dir(&ours, &legacy).unwrap());
            assert!(!ours.exists() && orphans(&ours).is_empty(), "Intcad starts with nothing to recover");
            for (name, text) in &files {
                assert_eq!(fs::read_to_string(upstream.join(name)).unwrap(), *text, "{name} is as upstream left it");
            }
        }
    }

    /// On Linux the base directory is `$XDG_DATA_HOME/intcad`, else `$HOME/.local/share/intcad`;
    /// Windows and macOS use their own base directories and title-case names (NOT_RUN here).
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_base_directory_uses_xdg_then_home() {
        let fixture = Fixture::new("linux-base");
        let root = fixture.path();
        let home = root.join("home");
        let probe = run_probe(root, &[]);
        assert_eq!(probe.recovery.as_deref(), Some(home.join(".local/share/intcad/recovery").as_path()));
        assert_eq!(probe.data.as_deref(), Some(home.join(".local/share/intcad").as_path()));

        let xdg = root.join("xdg");
        let probe = run_probe(root, &[("XDG_DATA_HOME", xdg.as_os_str())]);
        assert_eq!(probe.recovery.as_deref(), Some(xdg.join("intcad/recovery").as_path()));
        assert_eq!(probe.data.as_deref(), Some(xdg.join("intcad").as_path()));
    }
}
