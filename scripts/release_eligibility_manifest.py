"""Normalize one verified Platform compile-sample archive into per-selection digests.

This module is deliberately independent of admission. It reads the closed sample
members, rebuilds each measured Cargo selection through the reviewed observation
code, replaces only validated runner roots and Cargo-generated identifiers, and
hashes a canonical JSON manifest. It never trusts a digest produced by the
sampling lane.
"""

import argparse
from hashlib import sha256
from io import BytesIO
import json
from pathlib import Path, PurePosixPath
import re
import sys
from zipfile import BadZipFile, ZipFile

from release_eligibility import (
    EVIDENCE_LIMIT, observe_selection, parse_listing, validate_metadata_paths,
    validate_recording_paths, validate_tool_versions,
)
from release_eligibility_build import (
    _compile_path, cargo_messages, normalized_closure, pinned_compiler_argv, rustdoc_units,
)
from release_eligibility_policy import SELECTION_STAGES as STAGES
from release_eligibility_results import suite_header
from release_test_inventory import TARGETS


FORMAT = "platform-selection-manifest"
SCHEMA_VERSION = 1
SAMPLE_KIND = "platform-compile-sample"
SAMPLE_OUTPUT_NAME = "platform-compile-sample"
LANE_KIND = "platform-native-regression"
LANE_OUTPUT_NAME = "platform-regression"
SELECTION_MEMBERS = {"fetch.log", "metadata.json", *STAGES}
SAMPLE_MEMBERS = SELECTION_MEMBERS | {"metadata.stderr.log"}
MEMBERS = SAMPLE_MEMBERS
MANIFEST_OUTPUT_NAMES = {SAMPLE_KIND: SAMPLE_OUTPUT_NAME, LANE_KIND: LANE_OUTPUT_NAME}
HEX16 = re.compile(r"[0-9a-f]{16}")
HEX40 = re.compile(r"[0-9a-f]{40}")
HEX64 = re.compile(r"[0-9a-f]{64}")
REGISTRY = re.compile(r"(?:registry|sparse)\+([^#\s{}`\\]+)")
GIT = re.compile(r"git\+([^?#\s{}`\\]+)\?rev=([0-9a-f]{40})(?:#[^\s{}`\\]*)?")
URL = re.compile(r"[A-Za-z0-9._~:/?#\[\]@!$&'()*+,;=%-]+")
VALUE_OPTIONS = {
    "--allow", "--cap-lints", "--cfg", "--check-cfg", "--color", "--crate-name", "--crate-type",
    "--deny", "--edition", "--emit", "--error-format", "--extern", "--forbid", "--json",
    "--out-dir", "--target", "--test-args", "--test-run-directory", "--warn",
}
CODEGEN = {
    "debug-assertions", "debuginfo", "embed-bitcode", "extra-filename", "metadata", "opt-level",
    "overflow-checks", "split-debuginfo", "strip",
}
CODEGEN_FLAGS = {"prefer-dynamic"}
LINK_KINDS = {"dependency", "native"}
BUILD_LINK_KINDS = {"all", "crate", "dependency", "framework", "native"}
CUSTOM_BUILD_NAMES = {"build-script-build", "build-script-build.exe", "build_script_build.pdb"}


class ManifestError(ValueError):
    """The sample cannot be normalized without guessing."""


def require(condition, reason):
    if not condition:
        raise ManifestError(reason)


def canonical_json(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"))


def canonical_digest(value):
    return sha256((canonical_json(value) + "\n").encode("utf-8")).hexdigest()


def generated_token(identity):
    return sha256((FORMAT + "\n" + canonical_json(identity)).encode("utf-8")).hexdigest()[:16]


def opaque_value(name, value):
    """Reject option payloads that could carry a runner path."""
    require(isinstance(value, str) and value and "\0" not in value,
            f"invalid compiler option value: {name}")
    require("/" not in value and "\\" not in value and "~" not in value,
            f"path-like compiler option: {name}")
    require(re.search(r"""(?<![A-Za-z:])[A-Za-z]:(?=[A-Za-z0-9_.])""", value) is None,
            f"drive-relative compiler option: {name}")
    require(re.search(r"""(?:^|[^A-Za-z0-9_.-])\.{1,2}(?=$|[^A-Za-z0-9_.-])""",
                      value) is None,
            f"dot path component in compiler option: {name}")
    if name == "--emit":
        require(re.fullmatch(r"[a-z][a-z-]*(?:,[a-z][a-z-]*)*", value) is not None,
                "path-bearing --emit value")
    return value


def replace_generated(text, raw, token):
    """Replace one complete generated 16-hex token without touching longer hex."""
    require(re.fullmatch(r"[0-9a-f]{16}", raw) is not None, "malformed generated token")
    pattern = re.compile(rf"(?<![0-9a-f]){re.escape(raw)}(?![0-9a-f])")
    require(pattern.search(text) is not None, f"generated token is missing from {text}")
    return pattern.sub(token, text)


def package_provenance(package, paths, windows):
    source, name, version = package["package"]
    manifest = _compile_path(package["manifest"], windows)
    source_root = _compile_path(paths["source"], windows)
    home = _compile_path(paths["cargoHome"], windows)
    if source == "workspace":
        require(manifest.name == "Cargo.toml" and manifest.parent != source_root
                and manifest.is_relative_to(source_root),
                f"workspace package manifest is outside the source root: {name}")
        return {
            "kind": "workspace", "name": name, "version": version,
            "path": manifest.parent.relative_to(source_root).as_posix(),
        }
    registry = REGISTRY.fullmatch(source)
    if registry:
        url, = registry.groups()
        require(URL.fullmatch(url) is not None, "unsupported registry URL")
        require(manifest.name == "Cargo.toml" and manifest.parent.name == f"{name}-{version}"
                and manifest.is_relative_to(home / "registry" / "src"),
                f"registry package manifest is outside the Cargo registry source root: {name}")
        return {"kind": "registry", "url": url, "name": name, "version": version}
    git = GIT.fullmatch(source)
    if git:
        url, revision = git.groups()
        require(URL.fullmatch(url) is not None, "unsupported git URL")
        require(manifest.name == "Cargo.toml" and manifest.is_relative_to(home / "git" / "checkouts"),
                f"git package manifest is outside the Cargo git checkout root: {name}")
        parts = manifest.parent.relative_to(home / "git" / "checkouts").parts
        require(len(parts) >= 2 and re.fullmatch(r".+-[0-9a-f]{16}", parts[0]) is not None
                and re.fullmatch(r"[0-9a-f]{7,40}", parts[1]) is not None
                and revision.startswith(parts[1]), f"ambiguous git checkout layout: {name}")
        return {
            "kind": "git", "url": url, "revision": revision, "name": name,
            "path": "/".join(parts[2:]),
        }
    raise ManifestError(f"unsupported Cargo package source: {source}")


def package_ref(provenance):
    kind = provenance["kind"]
    if kind == "workspace":
        return f"workspace+{provenance['path']}"
    if kind == "registry":
        return f"registry+{provenance['url']}#{provenance['name']}@{provenance['version']}"
    if kind == "git":
        path = provenance["path"]
        return f"git+{provenance['url']}@{provenance['revision']}" + (f":{path}" if path else "")
    raise ManifestError("unknown package provenance")


class SamplePaths:
    """Render paths against the exact validated sample roots."""

    def __init__(self, target, paths, packages):
        self.target = target
        self.windows = target.endswith("-windows-msvc")
        self.roots = {
            "source": _compile_path(paths["source"], self.windows),
            "workspace": _compile_path(paths["workspace"], self.windows),
            "target": _compile_path(paths["target"], self.windows),
            "cargoHome": _compile_path(paths["cargoHome"], self.windows),
            "rustc": _compile_path(paths["rustc"], self.windows),
            "rustdoc": _compile_path(paths["rustdoc"], self.windows),
        }
        self.packages = []
        seen = set()
        for package_id, package in packages.items():
            provenance = package_provenance(package, paths, self.windows)
            root = _compile_path(package["manifest"], self.windows).parent
            require(root not in seen, f"ambiguous Cargo package root: {root}")
            seen.add(root)
            self.packages.append((root, provenance, package_id))
        self.packages.sort(key=lambda row: len(row[0].parts), reverse=True)
        self.provenance = {package_id: provenance for _, provenance, package_id in self.packages}

    def absolute(self, text, *, relative=None):
        require(isinstance(text, str) and text and "\0" not in text, "empty or invalid path")
        return self._render(_compile_path(text, self.windows, root=relative))

    def _render(self, path):
        for name in ("rustc", "rustdoc"):
            if path == self.roots[name]:
                return "{" + name + "}"
        for name in ("source", "workspace", "target"):
            root = self.roots[name]
            if path == root or path.is_relative_to(root):
                rel = path.relative_to(root).as_posix() if path != root else ""
                return "{" + name + "}" + ("/" + rel if rel else "")
        home = self.roots["cargoHome"]
        if path == home or path.is_relative_to(home):
            matches = [(root, provenance) for root, provenance, _ in self.packages
                       if path == root or path.is_relative_to(root)]
            require(matches, f"path is outside every locked Cargo package root: {path}")
            require(len(matches) == 1, f"ambiguous Cargo package path: {path}")
            root, provenance = matches[0]
            rel = path.relative_to(root).as_posix() if path != root else ""
            return "{" + package_ref(provenance) + "}" + ("/" + rel if rel else "")
        raise ManifestError(f"path is outside the validated sample roots: {path}")


def _split_value(args, index, name):
    token = args[index]
    if token == name:
        require(index + 1 < len(args), f"missing value for {name}")
        return args[index + 1], index + 2, False
    require(token.startswith(name + "="), f"malformed option {name}")
    return token[len(name) + 1:], index + 1, True


def _extern_value(value, paths, artifact_map):
    name, separator, path = value.partition("=")
    require(name and re.fullmatch(r"[\w-]+", name) is not None, "invalid --extern alias")
    if not separator:
        require(value == "proc_macro", "unrecognized sysroot extern marker")
        return value
    key = str(_compile_path(path, paths.windows))
    require(artifact_map is not None and key in artifact_map,
            "compiler extern is missing its artifact in this selection")
    return name + "=" + artifact_map[key]


def _codegen_value(value, token, facts):
    name, separator, option = value.partition("=")
    if name in CODEGEN_FLAGS:
        require(not separator, f"unsupported rustc codegen flag value: {value}")
        return value
    require(separator and name in CODEGEN, f"unsupported rustc codegen option: {value}")
    opaque_value(f"-C {name}", option)
    if name in ("metadata", "extra-filename"):
        require(token is not None, "this command must not carry generated identifiers")
        require(name not in facts, f"duplicate -C {name}")
        if name == "metadata":
            require(HEX16.fullmatch(option) is not None, "malformed rustc metadata token")
            facts[name] = option
            return f"metadata={token}"
        require(re.fullmatch(r"-[0-9a-f]{16}", option) is not None, "malformed rustc extra filename")
        facts[name] = option
        return f"extra-filename=-{token}"
    return value


def _link_value(value, paths):
    kind, separator, path = value.partition("=")
    require(separator and kind in LINK_KINDS, f"unsupported rustc library search kind: {value}")
    return kind + "=" + paths.absolute(path)


def normalize_argv(args, paths, *, relative, token, expected_input,
                   expected_target, role_target, rustdoc=False, artifact_map=None,
                   out_dir_map=None):
    """Return canonical argv and facts, binding it to the measured source."""
    require(isinstance(args, list) and args, "empty compiler argument list")
    output, positionals = [], []
    facts = {"test": False, "targets": [], "outDirs": [], "crateNames": [], "editions": [],
             "crateTypes": [], "externs": [], "runDirs": [], "testArgs": []}
    index = 0
    while index < len(args):
        arg = args[index]
        require(isinstance(arg, str) and arg and "\0" not in arg and not arg.startswith("@"),
                "invalid or response-file compiler argument")
        if arg == "--test":
            require(not facts["test"], "duplicate --test")
            facts["test"] = True
            output.append(arg)
            index += 1
            continue
        if arg.startswith("-C"):
            if arg == "-C":
                require(index + 1 < len(args), "missing value for -C")
                value, next_index, attached = args[index + 1], index + 2, False
            else:
                value, next_index, attached = arg[2:], index + 1, True
            canonical = _codegen_value(value, token, facts)
            output.append("-C" + canonical) if attached else output.extend(("-C", canonical))
            index = next_index
            continue
        if arg.startswith("-L"):
            if arg == "-L":
                require(index + 1 < len(args), "missing value for -L")
                value, next_index, attached = args[index + 1], index + 2, False
            else:
                value, next_index, attached = arg[2:], index + 1, True
            canonical = _link_value(value, paths)
            output.append("-L" + canonical) if attached else output.extend(("-L", canonical))
            index = next_index
            continue
        name = arg.split("=", 1)[0]
        if name in VALUE_OPTIONS:
            value, next_index, attached = _split_value(args, index, name)
            if name == "--out-dir":
                key = str(_compile_path(value, paths.windows))
                if out_dir_map is not None:
                    require(key in out_dir_map,
                            "compiler output directory is not an emitted artifact directory")
                    canonical = out_dir_map[key]
                else:
                    canonical = paths.absolute(value)
                facts["outDirs"].append(canonical)
            elif name == "--test-run-directory":
                canonical = paths.absolute(value)
                facts["runDirs"].append(canonical)
            elif name == "--extern":
                canonical = _extern_value(value, paths, artifact_map)
                facts["externs"].append(canonical)
            elif name == "--target":
                require(value == expected_target, "compiler target differs from the sample target")
                facts["targets"].append(value)
                canonical = value
            elif name == "--crate-name":
                facts["crateNames"].append(value)
                canonical = value
            elif name == "--edition":
                facts["editions"].append(value)
                canonical = value
            elif name == "--crate-type":
                facts["crateTypes"].append(value)
                canonical = value
            elif name == "--test-args":
                require(rustdoc, "test arguments outside a rustdoc invocation")
                require(value.startswith("--"), "rustdoc test argument is not an option")
                opaque_value("--test-args", value)
                facts["testArgs"].append(value)
                canonical = value
            else:
                canonical = opaque_value(name, value)
            if attached:
                output.append(f"{name}={canonical}")
            else:
                output.extend((name, canonical))
            index = next_index
            continue
        if arg.startswith("-"):
            raise ManifestError(f"unsupported compiler option: {arg}")
        positionals.append(paths.absolute(arg, relative=relative))
        output.append(positionals[-1])
        index += 1
    require(len(positionals) == 1, "compiler command must have one input path")
    require(positionals[0] == paths.absolute(expected_input),
            "compiler input path differs from the measured source")
    require(len(facts["targets"]) <= 1 and bool(facts["targets"]) == role_target,
            "compiler target role is inconsistent")
    return output, facts


def _target_identity(event, paths, packages):
    package = packages[event["package_id"]]
    target = event["target"]
    source = paths.absolute(target["src_path"])
    matches = []
    for candidate in package["targets"]:
        if (candidate.get("name") == target["name"] and candidate.get("kind") == target["kind"]
                and isinstance(candidate.get("src_path"), str)
                and _compile_path(candidate["src_path"], paths.windows)
                == _compile_path(target["src_path"], paths.windows)):
            matches.append(candidate)
    require(len(matches) == 1, f"compile unit does not match one locked Cargo target: {target['name']}")
    metadata_target = matches[0]
    for key in ("name", "kind", "crate_types", "src_path", "edition", "doc", "doctest", "test"):
        require(target[key] == metadata_target.get(key),
                f"compile artifact target differs from locked Cargo metadata: {key}")
    return {
        "name": target["name"],
        "kind": list(target["kind"]),
        "crateTypes": list(target["crate_types"]),
        "source": source,
        "edition": target["edition"],
        "doc": target["doc"],
        "doctest": target["doctest"],
        "test": target["test"],
    }


def _output_role(directory, paths):
    require(directory == paths.roots["target"]
            or directory.is_relative_to(paths.roots["target"]),
            f"compiler output is outside the target root: {directory}")
    rel = directory.relative_to(paths.roots["target"])
    parts = rel.parts
    if parts == ("ci", "deps"):
        return "host", "host-deps"
    if parts == (paths.target, "ci", "deps"):
        return "target", "target-deps"
    if len(parts) == 3 and parts[:2] == ("ci", "build"):
        return "host", "host-build"
    raise ManifestError(f"unsupported Cargo compile output placement: {directory}")


def prepare_unit(item, paths, packages):
    event, argv = item["event"], item["argv"]
    package_id = event["package_id"]
    package = packages[package_id]
    package_name = package["package"][1]
    target = _target_identity(event, paths, packages)
    require(isinstance(event["features"], list)
            and all(isinstance(feature, str) for feature in event["features"]),
            "invalid compiler features")
    raw_outputs = [_compile_path(name, paths.windows) for name in event["filenames"]]
    require(raw_outputs and (event["executable"] is None or event["executable"] in event["filenames"]),
            "compiler executable is not among its measured outputs")
    directories = {path.parent for path in raw_outputs}
    require(len(directories) == 1, "compiler outputs span multiple directories")
    directory, = directories
    role, output_role = _output_role(directory, paths)
    require(len(set(event["features"])) == len(event["features"]),
            "duplicate Cargo feature in compiler artifact")
    require(set(event["features"]) <= set(package["features"]),
            "compiler features are outside the locked resolution")
    if output_role == "host-build":
        match = re.fullmatch(re.escape(package_name) + r"-([0-9a-f]{16})", directory.name)
        require(match is not None,
                "custom-build output directory does not belong to its package")
        extra = match.group(1)
    else:
        extras = set()
        for raw in event["filenames"]:
            name = PurePosixPath(raw.replace("\\", "/")).name
            found = re.findall(r"-([0-9a-f]{16})(?=\.|$)", name)
            require(len(found) == 1,
                    f"compiler output does not use one extra filename: {name}")
            extras.add(found[0])
        require(len(extras) == 1, "compiler outputs use different extra filenames")
        extra, = extras
    identity = {
        "package": paths.provenance[package_id],
        "target": target,
        "role": role,
        "outputRole": output_role,
        "profile": event["profile"],
        "features": sorted(event["features"]),
    }
    unit_id = generated_token(identity)
    if output_role == "host-build":
        canonical_dir = paths._render(directory).rsplit("-", 1)[0] + "-" + unit_id
    else:
        expected = "{target}/ci/deps" if role == "host" else f"{{target}}/{paths.target}/ci/deps"
        require(paths._render(directory) == expected,
                "unexpected canonical compiler output directory")
        canonical_dir = expected
    canonical_outputs, raw_map = [], {}
    for raw in event["filenames"]:
        name = PurePosixPath(raw.replace("\\", "/")).name
        if output_role == "host-build":
            require(name in CUSTOM_BUILD_NAMES, f"unexpected custom-build output: {name}")
            canonical_name = name
        else:
            canonical_name = replace_generated(name, extra, unit_id)
        canonical = canonical_dir + "/" + canonical_name
        canonical_outputs.append(canonical)
        key = str(_compile_path(raw, paths.windows))
        require(key not in raw_map, f"duplicate compiler output path: {raw}")
        raw_map[key] = canonical
    require(len(set(canonical_outputs)) == len(canonical_outputs),
            "duplicate canonical compiler output")
    executable = None
    if event["executable"] is not None:
        executable_key = str(_compile_path(event["executable"], paths.windows))
        executable = raw_map.get(executable_key)
        require(executable is not None,
                "canonical executable is not among the canonical compiler outputs")
    return {
        "item": item,
        "packageName": package_name,
        "extra": extra,
        "directory": directory,
        "canonicalDir": canonical_dir,
        "rawMap": raw_map,
        "base": {
            "id": unit_id,
            "package": identity["package"],
            "target": target,
            "role": role,
            "outputRole": output_role,
            "profile": event["profile"],
            "features": identity["features"],
            "outputs": sorted(canonical_outputs),
            "executable": executable,
        },
    }


def finalize_unit(prepared, paths, artifact_map):
    item = prepared["item"]
    event, argv = item["event"], item["argv"]
    target = prepared["base"]["target"]
    role = prepared["base"]["role"]
    canonical_argv, facts = normalize_argv(
        argv, paths, relative=paths.roots["source"], token=prepared["base"]["id"],
        expected_input=event["target"]["src_path"], expected_target=paths.target,
        role_target=role == "target", artifact_map=artifact_map,
        out_dir_map={str(prepared["directory"]): prepared["canonicalDir"]})
    require(facts["test"] == event["profile"]["test"],
            "compiler --test differs from the measured profile")
    require("metadata" in facts and "extra-filename" in facts,
            "compiler command is missing a generated identifier")
    require(facts["extra-filename"][1:] == prepared["extra"],
            "compiler extra filename differs from its emitted artifacts")
    require(len(facts["crateNames"]) == 1
            and facts["crateNames"][0] == target["name"].replace("-", "_"),
            "compiler crate name differs from the measured target")
    require(len(facts["editions"]) == 1 and facts["editions"][0] == target["edition"],
            "compiler edition differs from the measured target")
    if event["profile"]["test"]:
        require(not facts["crateTypes"], "test compiler command has an unexpected crate type")
    else:
        require(facts["crateTypes"] == target["crateTypes"],
                "compiler crate types differ from the measured target")
    require(len(facts["outDirs"]) == 1
            and facts["outDirs"][0] == prepared["canonicalDir"],
            "compiler output directory differs from the emitted artifact directory")
    require(len(set(facts["externs"])) == len(facts["externs"]),
            "duplicate compiler extern alias")
    if prepared["base"]["outputRole"] == "host-build":
        require(prepared["directory"].name
                == f"{prepared['packageName']}-{prepared['extra']}",
                "custom-build output directory does not match its extra filename")
    return prepared["base"] | {"argv": canonical_argv}


def normalize_build_script(raw, paths, packages, custom_units, role_features):
    require(isinstance(raw, dict) and set(raw) == {
        "reason", "package_id", "linked_libs", "linked_paths", "cfgs", "env", "out_dir",
    }, "unexpected build-script-executed event shape")
    require(raw["reason"] == "build-script-executed", "invalid build-script-executed reason")
    package_id = raw["package_id"]
    require(isinstance(package_id, str),
            "invalid build-script package identity")
    require(package_id in packages and package_id in custom_units,
            "build-script execution has no compiled custom-build unit in this selection")
    package = packages[package_id]
    package_name = package["package"][1]
    require(package_id in role_features,
            "build-script package has no compiled unit in this selection")
    for name in ("linked_libs", "linked_paths", "cfgs"):
        require(isinstance(raw[name], list)
                and all(isinstance(value, str) and value for value in raw[name]),
                f"invalid build-script {name}")
    require(isinstance(raw["env"], list) and all(
        isinstance(row, list) and len(row) == 2
        and all(isinstance(value, str) and "\0" not in value for value in row)
        for row in raw["env"]), "invalid build-script environment")
    require(isinstance(raw["out_dir"], str) and raw["out_dir"],
            "invalid build-script output directory")
    out_dir = _compile_path(raw["out_dir"], paths.windows)
    require(out_dir.is_relative_to(paths.roots["target"]),
            f"build-script output is outside the target root: {out_dir}")
    rel = out_dir.relative_to(paths.roots["target"])
    parts = rel.parts
    if parts[:1] == (paths.target,):
        role = "target"
        require(len(parts) == 5 and parts[1:3] == ("ci", "build") and parts[4] == "out",
                f"unsupported target build-script output: {out_dir}")
        directory = parts[3]
    else:
        role = "host"
        require(len(parts) == 4 and parts[:2] == ("ci", "build") and parts[3] == "out",
                f"unsupported host build-script output: {out_dir}")
        directory = parts[2]
    match = re.fullmatch(re.escape(package_name) + r"-([0-9a-f]{16})", directory)
    require(match is not None, f"build-script directory does not belong to its package: {out_dir}")
    identity = {"kind": "build-script-execution",
                "package": paths.provenance[package_id], "role": role}
    event_id = generated_token(identity)
    build_units = sorted(
        row["id"] for row in custom_units[package_id]
        if row["features"] in role_features[package_id].get(role, set()))
    require(build_units,
            "build-script execution has no custom-build unit for its package and role")
    canonical_out = (f"{{target}}/{paths.target}/ci/build/{package_name}-{event_id}/out"
                     if role == "target"
                     else f"{{target}}/ci/build/{package_name}-{event_id}/out")
    linked_paths = []
    for value in raw["linked_paths"]:
        kind, separator, path = value.partition("=")
        if separator:
            require(kind in BUILD_LINK_KINDS, f"unsupported build-script link kind: {value}")
            linked_paths.append(kind + "=" + paths.absolute(path))
        else:
            linked_paths.append(paths.absolute(value))
    return {
        "id": event_id,
        "package": identity["package"],
        "role": role,
        "outDir": canonical_out,
        "buildUnits": build_units,
        "linkedLibs": list(raw["linked_libs"]),
        "linkedPaths": linked_paths,
        "cfgs": list(raw["cfgs"]),
        "env": [list(row) for row in raw["env"]],
    }


def normalize_rustdoc(suite, args, compiled, compiled_unit, paths, packages, artifact_map):
    event = compiled["event"]
    target = event["target"]
    kind = target["kind"][0]
    role = "host" if kind == "proc-macro" else "target"
    canonical, facts = normalize_argv(
        args, paths, relative=paths.roots["source"], token=None,
        expected_input=target["src_path"], expected_target=paths.target,
        role_target=role == "target", rustdoc=True, artifact_map=artifact_map)
    require(facts["test"], "rustdoc command is not a doctest invocation")
    require(len(facts["crateNames"]) == 1 and facts["crateNames"][0] == suite,
            "rustdoc crate name differs from its suite")
    require(facts["crateTypes"] == target["crate_types"],
            "rustdoc crate types differ from the compiled library")
    require(len(facts["editions"]) == 1 and facts["editions"][0] == target["edition"],
            "rustdoc edition differs from the compiled library")
    require("metadata" not in facts and "extra-filename" not in facts,
            "rustdoc command has a generated identifier")
    require(len(facts["runDirs"]) == 1, "rustdoc command lacks one test run directory")
    require(len(facts["testArgs"]) == 1, "rustdoc command lacks one test argument")
    require(len(set(facts["externs"])) == len(facts["externs"]),
            "duplicate rustdoc extern alias")
    package_root = _compile_path(packages[event["package_id"]]["manifest"], paths.windows).parent
    require(facts["runDirs"][0] == paths._render(package_root),
            "rustdoc test run directory differs from its package root")
    return {
        "suite": suite,
        "package": compiled_unit["package"],
        "role": role,
        "sourceUnit": compiled_unit["id"],
        "argv": canonical,
    }


def selected_units(selection, paths, packages):
    prepared, custom, role_features, artifact_map = [], {}, {}, {}
    for item in selection.values():
        row = prepare_unit(item, paths, packages)
        prepared.append(row)
        for key, canonical in row["rawMap"].items():
            require(key not in artifact_map, f"ambiguous compiler artifact path: {key}")
            artifact_map.update({key: canonical})
        package_id = item["event"]["package_id"]
        base = row["base"]
        if base["target"]["kind"] == ["custom-build"]:
            custom.setdefault(package_id, []).append({
                "id": base["id"], "features": tuple(base["features"]),
            })
        else:
            role_features.setdefault(package_id, {}).setdefault(base["role"], set()).add(
                tuple(base["features"]))
    ids = [row["base"]["id"] for row in prepared]
    require(len(set(ids)) == len(ids), "duplicate canonical compile unit")
    units = [finalize_unit(row, paths, artifact_map) for row in prepared]
    units.sort(key=canonical_json)
    return units, custom, role_features, artifact_map


def build_script_events(raw, paths, packages, custom_units, role_features):
    events, _ = cargo_messages(raw)
    require({event.get("reason") for event in events}
            <= {"compiler-artifact", "build-script-executed", "build-finished"},
            "unexpected Cargo message reason")
    executed = [event for event in events if event.get("reason") == "build-script-executed"]
    require(executed, "selection has no build-script executions")
    normalized, seen = [], set()
    for event in executed:
        package_id = event.get("package_id")
        row = normalize_build_script(event, paths, packages, custom_units, role_features)
        identity = (package_id, row["role"])
        require(identity not in seen, "duplicate build-script execution for one custom-build unit")
        seen.add(identity)
        normalized.append(row)
    require(set(custom_units) == {event["package_id"] for event in executed},
            "custom-build units and build-script executions differ")
    referenced = {unit_id for row in normalized for unit_id in row["buildUnits"]}
    require(referenced == {row["id"] for rows in custom_units.values() for row in rows},
            "compiled custom-build unit has no role-scoped execution")
    normalized.sort(key=canonical_json)
    return normalized


def doc_invocations(raw, target, rustdoc_path):
    rows, suite = {}, None
    for line in raw.decode("utf-8").splitlines():
        if line.lstrip().startswith("Doc-tests "):
            suite = suite_header(line)
        elif match := re.fullmatch(r"\s*Running `(.+)`", line):
            args = pinned_compiler_argv(match[1], "rustdoc", target, str(rustdoc_path))
            if args is None:
                continue
            require(suite is not None and suite not in rows,
                    "rustdoc invocation does not belong to a unique suite")
            rows[suite] = args
    return rows


def doc_rustdoc_units(raw, selection, paths, packages, artifact_map):
    listing = parse_listing(raw)
    rustdoc_units(
        raw, paths.target, listing.keys(), packages, test_args=("--list",),
        rustdoc_path=str(paths.roots["rustdoc"]), workspace_root=paths.roots["source"])
    invocations = doc_invocations(raw, paths.target, paths.roots["rustdoc"])
    require(invocations.keys() == listing.keys(), "rustdoc invocations differ from the doc listing")
    rows = []
    for suite, args in invocations.items():
        compiled = [item for item in selection.values()
                    if item["event"]["target"]["name"] == suite
                    and item["event"]["target"]["kind"] in (["lib"], ["proc-macro"])
                    and not item["event"]["profile"]["test"]
                    and packages[item["event"]["package_id"]]["package"][0] == "workspace"]
        require(len(compiled) == 1, "doctest has no unique workspace library artifact")
        compiled_unit = finalize_unit(prepare_unit(compiled[0], paths, packages),
                                      paths, artifact_map)
        rows.append(normalize_rustdoc(suite, args, compiled[0], compiled_unit, paths, packages,
                                      artifact_map))
    rows.sort(key=canonical_json)
    return listing, rows


def canonical_manifests(record, files, *, target=None, kind=SAMPLE_KIND,
                        output_name=SAMPLE_OUTPUT_NAME):
    require(kind in MANIFEST_OUTPUT_NAMES and MANIFEST_OUTPUT_NAMES[kind] == output_name,
            "manifest record kind and output root do not match")
    require(isinstance(record, dict), "evidence record is not an object")
    require(isinstance(files, dict) and set(files) == SELECTION_MEMBERS,
            "manifest selection members are incomplete")
    target = target or record.get("target")
    require(target in TARGETS, "unsupported evidence target")
    require(record.get("schemaVersion") == 1 and record.get("kind") == kind,
            "not a supported Platform evidence record")
    require(record.get("target") == target and record.get("profile") == "ci",
            "evidence target or profile differs")
    source = record.get("source")
    require(isinstance(source, dict) and set(source) == {"revision", "tree", "lockSha256"}
            and isinstance(source["revision"], str) and HEX40.fullmatch(source["revision"])
            and isinstance(source["tree"], str) and HEX40.fullmatch(source["tree"])
            and isinstance(source["lockSha256"], str) and HEX64.fullmatch(source["lockSha256"]),
            "invalid evidence source identity")
    paths = record.get("paths")
    validate_recording_paths(paths, target, output_name=output_name)
    tools = record.get("tools")
    require(isinstance(tools, dict) and set(tools) == {"cargo", "rustc", "rustdoc"},
            "evidence tool identity is incomplete")
    validate_tool_versions(tools, target)
    try:
        metadata = json.loads(files["metadata.json"])
    except (json.JSONDecodeError, UnicodeDecodeError) as exc:
        raise ManifestError("Cargo metadata is not valid JSON") from exc
    require(isinstance(metadata, dict), "Cargo metadata is not an object")
    try:
        packages, closure = normalized_closure(files["metadata.json"])
        validate_metadata_paths(files["metadata.json"], packages, target, paths,
                                output_name=output_name)
    except (AttributeError, KeyError, TypeError, ValueError) as exc:
        raise ManifestError("Cargo metadata shape is invalid") from exc
    measured = record.get("measured")
    require(isinstance(measured, dict), "sample measured evidence is missing")
    if kind == LANE_KIND:
        build_context = measured.get("buildContext")
        require(isinstance(build_context, dict), "lane build context evidence is missing")
        locked = build_context.get("lockedClosureSha256")
    else:
        locked = measured.get("lockedClosureSha256")
    require(isinstance(locked, str) and HEX64.fullmatch(locked) is not None,
            "sample locked Cargo closure is missing or malformed")
    require(locked == closure,
            "sample locked Cargo closure differs from its metadata")
    normalizer = SamplePaths(target, paths, packages)
    registry, observed = {}, {}
    for stage in STAGES:
        selection, _ = observe_selection(stage, files[stage], packages, target, paths, registry)
        observed[stage] = selection
        registry.update(selection)
    manifests = {}
    for stage in STAGES:
        units, custom_units, role_features, artifact_map = selected_units(
            observed[stage], normalizer, packages)
        scripts = build_script_events(files[stage], normalizer, packages, custom_units,
                                      role_features)
        rustdoc = []
        if stage == "doc-all.log":
            _, rustdoc = doc_rustdoc_units(files[stage], observed[stage], normalizer, packages,
                                           artifact_map)
        manifests[stage] = {
            "format": FORMAT,
            "schemaVersion": SCHEMA_VERSION,
            "target": target,
            "stage": stage,
            "units": units,
            "buildScripts": scripts,
            "rustdoc": rustdoc,
        }
    return manifests


def manifest_summary(target, manifests):
    return {
        "schemaVersion": SCHEMA_VERSION,
        "kind": "platform-selection-manifests",
        "target": target,
        "selectionManifests": {
            stage: {
                "units": len(manifest["units"]),
                "buildScripts": len(manifest["buildScripts"]),
                "rustdoc": len(manifest["rustdoc"]),
                "sha256": canonical_digest(manifest),
            }
            for stage, manifest in manifests.items()
        },
    }


def read_sample(raw, *, target=None):
    require(isinstance(raw, bytes) and len(raw) <= EVIDENCE_LIMIT,
            "sample archive exceeds the evidence budget")
    try:
        archive = ZipFile(BytesIO(raw))
    except BadZipFile as exc:
        raise ManifestError("sample archive is not a ZIP") from exc
    with archive:
        names = archive.namelist()
        require(len(names) == len(set(names)) and set(names) == SAMPLE_MEMBERS | {"sample.json"},
                "sample archive membership is invalid")
        require(sum(entry.file_size for entry in archive.infolist()) <= EVIDENCE_LIMIT,
                "sample archive expands beyond the evidence budget")
        files = {name: archive.read(name) for name in names if name != "sample.json"}
        try:
            record = json.loads(archive.read("sample.json"))
        except (json.JSONDecodeError, UnicodeDecodeError) as exc:
            raise ManifestError("sample record is not valid JSON") from exc
    require(isinstance(record, dict), "sample record is not an object")
    target = target or record.get("target")
    require(record.get("target") == target and target in TARGETS,
            "sample target differs from the requested target")
    require(record.get("kind") == SAMPLE_KIND and record.get("schemaVersion") == 1,
            "not a Platform compile sample")
    require(record.get("files") == {name: sha256(content).hexdigest() for name, content in files.items()},
            "sample member digest differs")
    return record, files


def normalize_archive(raw, *, target=None, include_manifests=False):
    record, files = read_sample(raw, target=target)
    manifests = canonical_manifests(record, {name: files[name] for name in SELECTION_MEMBERS},
                                    target=target)
    result = manifest_summary(record["target"], manifests)
    if include_manifests:
        result["manifests"] = manifests
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", required=True, help="closed Platform compile-sample ZIP")
    parser.add_argument("--target", choices=sorted(TARGETS), help="expected target triple")
    parser.add_argument("--include-manifests", action="store_true",
                        help="include canonical manifests beside their digests")
    args = parser.parse_args()
    try:
        result = normalize_archive(Path(args.archive).read_bytes(), target=args.target,
                                   include_manifests=args.include_manifests)
    except (OSError, ValueError) as exc:
        parser.exit(1, f"manifest normalization blocked: {exc}\n")
    json.dump(result, sys.stdout, indent=2, sort_keys=True)
    sys.stdout.write("\n")


if __name__ == "__main__":
    main()
