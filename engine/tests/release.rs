//! S-162: releases, as far as they go without one. Two scripts that decide whether a
//! thing may be packaged, and a workflow that must not be able to publish by accident.

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

fn repo() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}

fn said(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

// ---------------------------------------------------------------------------
// The workflow: a job that can publish is behind a pushed tag *and* the owner's switch.
// ---------------------------------------------------------------------------

/// How a job gets something out of the building: a registry login, a push, a release, a
/// token that can write. A job naming any of these is a publishing job.
const PUBLISHES: [&str; 12] = [
    "push: true",
    "docker/login-action",
    "docker push",
    "gh release",
    "action-gh-release",
    "upload-release-asset",
    "cargo publish",
    "npm publish",
    "twine upload",
    "packages: write",
    "contents: write",
    "id-token: write",
];

/// The three parts of the gate, as they must appear in a publishing job's own `if:`.
///
/// The first is S-185's. A run started by hand can be started *on a tag*, and then its
/// `github.ref` is that tag: the other two parts are satisfied without anything having
/// been pushed. "Run workflow" is a dry run, and this is the part that makes it one.
const BY_A_PUSH: &str = "github.event_name == 'push'";
const ON_A_TAG: &str = "startsWith(github.ref, 'refs/tags/v')";
const OWNER_SAID_SO: &str = "vars.RELEASE_PUBLISH == 'true'";

/// The workflow's jobs, as `(name, text)`. Read by indentation, which is all the
/// structure the rule needs: a job starts at a two-space key under `jobs:`.
fn jobs(workflow: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut inside = false;
    for line in workflow.lines() {
        if !line.starts_with(' ') && !line.is_empty() && !line.starts_with('#') {
            inside = line.trim_end() == "jobs:";
            continue;
        }
        if !inside {
            continue;
        }
        let key = line.strip_prefix("  ").filter(|rest| !rest.starts_with([' ', '#']));
        match key.and_then(|rest| rest.trim_end().strip_suffix(':')) {
            Some(name) => out.push((name.to_string(), String::new())),
            None => {
                if let Some((_, body)) = out.last_mut() {
                    body.push_str(line);
                    body.push('\n');
                }
            }
        }
    }
    out
}

/// The terms of a job's condition: what stands between the `&&`s of its `if:`. A part of
/// the gate has to be one of them, whole. With a `!( … )` around it, or inside a longer
/// expression, the words are all there and mean something else — and a rule that looks
/// for the words would be satisfied by a gate that says the opposite.
fn terms(gate: &str) -> Vec<&str> {
    let inside = gate.trim().strip_prefix("if:").unwrap_or(gate).trim();
    let inside = inside.strip_prefix("${{").unwrap_or(inside);
    let inside = inside.strip_suffix("}}").unwrap_or(inside);
    inside.split("&&").map(str::trim).collect()
}

/// Everything wrong with a release workflow, as sentences. Empty means it cannot publish
/// without a pushed tag and the owner's switch.
fn faults(workflow: &str) -> Vec<String> {
    let mut out = Vec::new();
    let found = jobs(workflow);
    if found.is_empty() {
        out.push("has no jobs, so nothing was checked".to_string());
    }
    for (name, body) in &found {
        // Comments say what a job does not do; only what it does counts.
        let code: String = body
            .lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n");
        let Some(how) = PUBLISHES.iter().find(|word| code.contains(**word)) else {
            continue;
        };
        // The job's own condition: an `if:` at the job's level, not a step's.
        let gate = code
            .lines()
            .find(|l| l.starts_with("    if:"))
            .unwrap_or_default();
        for (part, what) in [
            (BY_A_PUSH, "a push, so a run started by hand on a tag would publish"),
            (ON_A_TAG, "a v* tag"),
            (OWNER_SAID_SO, "RELEASE_PUBLISH"),
        ] {
            if !terms(gate).contains(&part) {
                out.push(format!("job {name} can publish ({how}) and is not gated on {what}"));
            }
        }
        if gate.contains("||") {
            out.push(format!("job {name} can publish ({how}) and its gate has an `||` in it"));
        }
    }

    // The default token: read-only at the top, so a job that forgets to ask gets nothing.
    let top: String = workflow
        .lines()
        .skip_while(|l| l.trim_end() != "permissions:")
        .skip(1)
        .take_while(|l| l.starts_with(' '))
        .collect::<Vec<_>>()
        .join("\n");
    if top.trim() != "contents: read" {
        out.push(format!("top-level permissions are {:?}, not `contents: read`", top.trim()));
    }
    for trigger in ["pull_request", "schedule:", "release:", "branches:"] {
        let on: String = workflow
            .lines()
            .skip_while(|l| l.trim_end() != "on:")
            .skip(1)
            .take_while(|l| l.starts_with(' ') || l.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if on.contains(trigger) {
            out.push(format!("is triggered by `{trigger}`; a release starts from a tag or by hand"));
        }
    }
    out
}

#[test]
fn the_release_workflow_cannot_publish_without_a_pushed_tag_and_the_owners_switch() {
    let workflow = std::fs::read_to_string(repo().join(".github/workflows/release.yml")).unwrap();
    assert_eq!(faults(&workflow), Vec::<String>::new());

    // It can still be started by hand, which is what makes the third part of the gate
    // matter: the button exists, and on a tag it must be a dry run like anywhere else.
    assert!(workflow.lines().any(|l| l.trim_end() == "  workflow_dispatch:"));

    // And the rule was looking at something: there are publishing jobs, and jobs that
    // build without being able to publish.
    let found = jobs(&workflow);
    let publishing = found
        .iter()
        .filter(|(_, body)| PUBLISHES.iter().any(|w| body.contains(w)))
        .count();
    assert_eq!(publishing, 2, "expected the image and the release to be the publishing jobs");
    assert!(found.len() > publishing, "every job publishes; nothing is a dry run");
}

/// CI runs on every pull request and every push to main. None of that may publish.
#[test]
fn the_ci_workflow_publishes_nothing() {
    let workflow = std::fs::read_to_string(repo().join(".github/workflows/ci.yml")).unwrap();
    for (name, body) in jobs(&workflow) {
        for word in PUBLISHES {
            assert!(!body.contains(word), "ci job {name} names {word}");
        }
    }
    assert_eq!(jobs(&workflow).len(), 3, "the ci jobs were not read");
}

const HEAD: &str = "on:\n  push:\n    tags: [\"v*\"]\n\npermissions:\n  contents: read\n\njobs:\n";

#[test]
fn the_rule_catches_what_it_is_for() {
    let gated = format!("    if: ${{{{ {BY_A_PUSH} && {ON_A_TAG} && {OWNER_SAID_SO} }}}}\n");
    let pushes = "    steps:\n      - uses: docker/build-push-action@v6\n        with:\n          push: true\n";
    let job = |gate: &str, body: &str| format!("{HEAD}  ship:\n    runs-on: ubuntu-latest\n{gate}{body}");

    assert!(faults(&job(&gated, pushes)).is_empty());
    assert!(faults(&job("", "    steps:\n      - run: cargo build\n")).is_empty());
    // A comment about pushing is not a push.
    assert!(faults(&job("", "    steps:\n      # never: push: true\n      - run: ls\n")).is_empty());

    // No gate at all: all three parts are missing.
    assert_eq!(faults(&job("", pushes)).len(), 3);
    // Two parts of the three, whichever is left out.
    let no_switch = format!("    if: ${{{{ {BY_A_PUSH} && {ON_A_TAG} }}}}\n");
    let no_tag = format!("    if: ${{{{ {BY_A_PUSH} && {OWNER_SAID_SO} }}}}\n");
    assert_eq!(faults(&job(&no_switch, pushes)), ["job ship can publish (push: true) and is not gated on RELEASE_PUBLISH"]);
    assert_eq!(faults(&job(&no_tag, pushes)), ["job ship can publish (push: true) and is not gated on a v* tag"]);
    // The gate as it was until S-185: a tag and the switch, however the run was started.
    // "Run workflow" with a tag chosen is a run on a tag.
    let by_hand_too = format!("    if: ${{{{ {ON_A_TAG} && {OWNER_SAID_SO} }}}}\n");
    assert_eq!(
        faults(&job(&by_hand_too, pushes)),
        ["job ship can publish (push: true) and is not gated on a push, so a run started by hand on a tag would publish"]
    );
    // Saying what the run must not be is not saying what it must be: a trigger added
    // later would walk through it.
    let not_by_hand = format!("    if: ${{{{ github.event_name != 'workflow_dispatch' && {ON_A_TAG} && {OWNER_SAID_SO} }}}}\n");
    assert_eq!(faults(&job(&not_by_hand, pushes)).len(), 1);
    // All three, joined so that one is enough.
    let either = format!("    if: ${{{{ {BY_A_PUSH} && {ON_A_TAG} || {OWNER_SAID_SO} }}}}\n");
    assert!(faults(&job(&either, pushes))
        .contains(&"job ship can publish (push: true) and its gate has an `||` in it".to_string()));
    // The words of a part with a "not" in front of them, or of all three with one around
    // them: every word the rule looks for is there, and the gate means the opposite.
    let not_a_push = format!("    if: ${{{{ !({BY_A_PUSH}) && {ON_A_TAG} && {OWNER_SAID_SO} }}}}\n");
    assert_eq!(
        faults(&job(&not_a_push, pushes)),
        ["job ship can publish (push: true) and is not gated on a push, so a run started by hand on a tag would publish"]
    );
    let none_of_it = format!("    if: ${{{{ !({BY_A_PUSH} && {ON_A_TAG} && {OWNER_SAID_SO}) }}}}\n");
    assert_eq!(faults(&job(&none_of_it, pushes)).len(), 2);
    let not_the_switch = format!("    if: ${{{{ {BY_A_PUSH} && {ON_A_TAG} && {OWNER_SAID_SO} == false }}}}\n");
    assert_eq!(faults(&job(&not_the_switch, pushes)), ["job ship can publish (push: true) and is not gated on RELEASE_PUBLISH"]);
    // A fourth condition only narrows it, and the order is nobody's business.
    let narrower = format!("    if: ${{{{ {OWNER_SAID_SO} && github.repository_owner == 'someone' && {ON_A_TAG} && {BY_A_PUSH} }}}}\n");
    assert_eq!(faults(&job(&narrower, pushes)), Vec::<String>::new());
    // A gate on a step is not a gate on the job that holds the write token.
    let step_gate = format!("    permissions:\n      contents: write\n    steps:\n      - if: ${{{{ {BY_A_PUSH} && {ON_A_TAG} && {OWNER_SAID_SO} }}}}\n        run: gh release create v1\n");
    assert_eq!(faults(&job("", &step_gate)).len(), 3);
    // Every other way out counts as publishing.
    for how in ["      - uses: docker/login-action@v3\n", "      - run: cargo publish\n", "    permissions:\n      id-token: write\n"] {
        assert_eq!(faults(&job("", how)).len(), 3, "{how}");
    }

    // A wide default token, and a trigger that is not a tag.
    let wide = job(&gated, pushes).replace("permissions:\n  contents: read", "permissions:\n  contents: write");
    assert_eq!(faults(&wide).len(), 1);
    let on_main = job(&gated, pushes).replace("    tags: [\"v*\"]", "    branches: [main]");
    assert_eq!(faults(&on_main).len(), 1);
    assert_eq!(faults("name: nothing\n").len(), 2);
}

// ---------------------------------------------------------------------------
// release-check.sh: the tag is the version, or nothing is built.
// ---------------------------------------------------------------------------

fn release_check(tag: &str) -> Output {
    Command::new("bash")
        .arg(repo().join("scripts/release-check.sh"))
        .arg(tag)
        .output()
        .unwrap()
}

#[test]
fn a_tag_that_is_the_manifests_version_passes_and_prints_it() {
    let version = env!("CARGO_PKG_VERSION");
    let output = release_check(&format!("v{version}"));
    assert!(output.status.success(), "{}", said(&output));
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), version);
}

#[test]
fn a_tag_that_is_not_the_manifests_version_is_refused() {
    for tag in ["v99.0.0", "v0.0.0"] {
        let output = release_check(tag);
        assert!(!output.status.success(), "{tag} was accepted");
        assert!(said(&output).contains("does not match"), "{}", said(&output));
    }
    // Not a release tag at all — including the right number without its `v`.
    for tag in [env!("CARGO_PKG_VERSION"), "", "latest", "v1", "v1.2", "v1.2.3; rm -rf x", "refs/tags/v0.1.0"] {
        let output = release_check(tag);
        assert!(!output.status.success(), "{tag:?} was accepted");
        assert!(said(&output).contains("not a release tag"), "{}", said(&output));
    }
}

// ---------------------------------------------------------------------------
// package.sh: no dashboard, no archive.
// ---------------------------------------------------------------------------

const ASSET: &str = "/assets/index-AbC123xy.js";

/// A tree shaped like the repository, as small as the script needs: its own copy of the
/// script, a manifest, a README, and — when `dashboard` — a built `ui/dist`.
fn tree(dashboard: bool) -> TempDir {
    let dir = TempDir::new().unwrap();
    let write = |relative: &str, text: &str| {
        let path = dir.path().join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("engine/Cargo.toml", "[package]\nname = \"graphify\"\nversion = \"9.8.7\"\n\n[dependencies]\nx = { version = \"1\" }\n");
    write("README.md", "# graphify\n");
    write(
        "scripts/package.sh",
        &std::fs::read_to_string(repo().join("scripts/package.sh")).unwrap(),
    );
    if dashboard {
        write(
            "ui/dist/index.html",
            &format!("<html><script type=\"module\" src=\"{ASSET}\"></script></html>\n"),
        );
    }
    dir
}

/// A stand-in for the engine binary: bytes that do, or do not, carry the dashboard.
fn binary(dir: &TempDir, contents: &str) -> PathBuf {
    let path = dir.path().join("built-graphify");
    std::fs::write(&path, contents).unwrap();
    path
}

fn package(dir: &TempDir, bin: &Path) -> Output {
    Command::new("bash")
        .arg(dir.path().join("scripts/package.sh"))
        .arg("some-target")
        .env("GRAPHIFY_BIN", bin)
        .env_remove("GRAPHIFY_DIST")
        .output()
        .unwrap()
}

/// What a refused run leaves in `dist/`: nothing.
fn leftovers(dir: &TempDir) -> Vec<String> {
    match std::fs::read_dir(dir.path().join("dist")) {
        Ok(entries) => entries.map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect(),
        Err(_) => Vec::new(),
    }
}

#[test]
fn a_binary_that_carries_the_dashboard_is_packed_with_its_checksum() {
    let dir = tree(true);
    let bin = binary(&dir, &format!("\0\0ELF\0…{ASSET}…\0"));
    let output = package(&dir, &bin);
    assert!(output.status.success(), "{}", said(&output));

    let archive = dir.path().join("dist/graphify-9.8.7-some-target.tar.gz");
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), archive.to_string_lossy());

    // The checksum file is the archive's, in the form `sha256sum -c` reads.
    let sum = std::fs::read_to_string(archive.with_extension("gz.sha256")).unwrap();
    let digest: String = Sha256::digest(std::fs::read(&archive).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(sum.trim(), format!("{digest}  graphify-9.8.7-some-target.tar.gz"));

    // One directory, the binary and the README, and nothing else.
    let listing = Command::new("tar").arg("-tzf").arg(&archive).output().unwrap();
    let mut names: Vec<String> = String::from_utf8_lossy(&listing.stdout)
        .lines()
        .map(|l| l.trim_end_matches('/').to_string())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "graphify-9.8.7-some-target",
            "graphify-9.8.7-some-target/README.md",
            "graphify-9.8.7-some-target/graphify",
        ]
    );
    let mut left = leftovers(&dir);
    left.sort();
    assert_eq!(left.len(), 2, "{left:?}");
}

#[test]
fn a_binary_compiled_without_the_dashboard_is_not_packed() {
    // No `ui/dist` at all.
    let dir = tree(false);
    let bin = binary(&dir, &format!("ELF {ASSET}"));
    let output = package(&dir, &bin);
    assert!(!output.status.success());
    assert!(said(&output).contains("compiled without the dashboard"), "{}", said(&output));
    assert!(leftovers(&dir).is_empty(), "{:?}", leftovers(&dir));

    // A `ui/dist`, and a binary that was built before it or against another one.
    let dir = tree(true);
    for stale in ["ELF and nothing else", "ELF /assets/index-OLDER000.js"] {
        let output = package(&dir, &binary(&dir, stale));
        assert!(!output.status.success(), "a binary without {ASSET} was packed");
        assert!(said(&output).contains("not compiled against this ui/dist"), "{}", said(&output));
        assert!(leftovers(&dir).is_empty(), "{:?}", leftovers(&dir));
    }

    // An `index.html` that is not a built page.
    std::fs::write(dir.path().join("ui/dist/index.html"), "<html>source, not a build</html>").unwrap();
    let output = package(&dir, &binary(&dir, "ELF"));
    assert!(!output.status.success());
    assert!(said(&output).contains("not a built dashboard"), "{}", said(&output));
}

#[test]
fn nothing_is_packed_without_a_binary_or_a_target() {
    let dir = tree(true);
    let output = package(&dir, &dir.path().join("not-built"));
    assert!(!output.status.success());
    assert!(said(&output).contains("no binary at"), "{}", said(&output));
    assert!(leftovers(&dir).is_empty());

    let output = Command::new("bash").arg(dir.path().join("scripts/package.sh")).output().unwrap();
    assert!(!output.status.success());
    assert!(said(&output).contains("usage"), "{}", said(&output));
}
