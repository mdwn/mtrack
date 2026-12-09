// Copyright (C) 2026 Michael Wilson <mike@mdwn.dev>
//
// This program is free software: you can redistribute it and/or modify it under
// the terms of the GNU General Public License as published by the Free Software
// Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS
// FOR A PARTICULAR PURPOSE. See the GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License along with
// this program. If not, see <https://www.gnu.org/licenses/>.
//
//! Pulls from a folder and from the reference server
//! ([`crate::standin::layout`]), each published by `mtrack-core`'s
//! publisher, and taken.

use std::path::Path;

use mtrack_core::project::layout::{self as published_layout, PublishOptions};

use super::*;
use crate::deliver::arrival;
use crate::deliver::record::By;
use crate::standin::layout::LayoutServer;

fn write(root: &Path, path: &str, contents: &[u8]) {
    let file = file_at(root, path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, contents).unwrap();
}

/// A show whose version `version` differs from every other in Neon's
/// files, each of a length of its own; Hold On is the same in every one.
fn show(root: &Path, version: u64) {
    write(root, "mtrack.yaml", b"songs: songs\n");
    write(
        root,
        "songs/Hold On/song.yaml",
        b"kind: song\nname: Hold On\n",
    );
    write(
        root,
        "songs/Neon/song.yaml",
        format!(
            "kind: song\nname: Neon\n# v{version}{}\n",
            "+".repeat(version as usize)
        )
        .as_bytes(),
    );
    let noise: Vec<u8> = (0..40_000u32 + version as u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8 ^ version as u8)
        .collect();
    write(root, "songs/Neon/notes.bin", &noise);
}

/// The show at `version`, published into `root` as that version.
fn published(root: &Path, version: u64) {
    let project = tempfile::tempdir().unwrap();
    show(project.path(), version);
    published_layout::publish(
        &Manifest::of_dir(project.path()).unwrap(),
        project.path(),
        root,
        &PublishOptions {
            version: Some(version),
            published: Some("2026-12-08T17:20:00Z".into()),
            by: Some("Alex".into()),
            ..PublishOptions::default()
        },
    )
    .unwrap();
}

fn rig() -> (tempfile::TempDir, StateDir) {
    let dir = tempfile::tempdir().unwrap();
    let state = StateDir::of(dir.path());
    (dir, state)
}

async fn pull_from(
    state: &StateDir,
    from: &str,
    options: &Options,
) -> Result<Pulled, DeliverError> {
    pull(state, from, options, &mut |_, _| {}).await
}

fn take_it(state: &StateDir) -> take::Taken {
    take::take(state, &state.project().join("mtrack.yaml"), &By::terminal()).unwrap()
}

fn same_files(a: &Path, b: &Path) {
    assert_eq!(Manifest::of_dir(a).unwrap(), Manifest::of_dir(b).unwrap());
}

#[tokio::test]
async fn a_show_pulled_from_a_folder_arrives_whole_and_is_taken_byte_for_byte() {
    let root = tempfile::tempdir().unwrap();
    published(root.path(), 14);
    let (dir, state) = rig();
    let pulled = pull_from(&state, root.path().to_str().unwrap(), &Options::default())
        .await
        .unwrap();
    assert_eq!((pulled.version, pulled.fetched_files), (14, 4));
    let arrival = arrival::read(&state).unwrap().unwrap();
    assert!(arrival.whole);
    assert_eq!(arrival.marker.by.as_deref(), Some("Alex"));
    assert_eq!(arrival.marker.sent.as_deref(), Some("2026-12-08T17:20:00Z"));
    assert_eq!(take_it(&state).version, 14);
    let expected = tempfile::tempdir().unwrap();
    show(expected.path(), 14);
    same_files(dir.path(), expected.path());

    // Pulled again: it plays it already.
    assert!(matches!(
        pull_from(&state, root.path().to_str().unwrap(), &Options::default()).await,
        Err(DeliverError::Nothing(message)) if message == "This rig already plays v14."
    ));
}

#[tokio::test]
async fn the_files_the_project_has_already_are_not_fetched() {
    let root = tempfile::tempdir().unwrap();
    published(root.path(), 14);
    let (_dir, state) = rig();
    let from = root.path().to_str().unwrap();
    pull_from(&state, from, &Options::default()).await.unwrap();
    take_it(&state);
    published(root.path(), 15);
    let pulled = pull_from(&state, from, &Options::default()).await.unwrap();
    assert_eq!(
        (pulled.fetched_files, pulled.from_project),
        (2, 2),
        "Neon's two files fetched, the config and Hold On linked"
    );
    assert_eq!(take_it(&state).version, 15);
}

#[tokio::test]
async fn versions_go_forward_from_a_source_unless_older_is_allowed() {
    let root = tempfile::tempdir().unwrap();
    let from = root.path().to_str().unwrap().to_string();
    published(root.path(), 5);
    let (_dir, state) = rig();
    pull_from(&state, &from, &Options::default()).await.unwrap();
    take_it(&state);

    // v4, put there by hand: a publisher would refuse to.
    let other = tempfile::tempdir().unwrap();
    published(other.path(), 4);
    let project_json = std::fs::read(other.path().join("project.json")).unwrap();
    for entry in ["manifests", "blobs"] {
        for file in std::fs::read_dir(other.path().join(entry)).unwrap() {
            let file = file.unwrap();
            std::fs::copy(file.path(), root.path().join(entry).join(file.file_name())).unwrap();
        }
    }
    std::fs::write(root.path().join("project.json"), &project_json).unwrap();
    let older = pull_from(&state, &from, &Options::default())
        .await
        .unwrap_err();
    assert_eq!(older.exit_code(), 4, "{older}");
    assert!(arrival::read(&state).unwrap().is_none(), "nothing arrived");
    let allowed = Options {
        allow_older: true,
        ..Options::default()
    };
    assert_eq!(pull_from(&state, &from, &allowed).await.unwrap().version, 4);

    // v5 again, with v4's files: not the v5 this rig took.
    let text = String::from_utf8(project_json)
        .unwrap()
        .replace("\"version\": 4", "\"version\": 5");
    std::fs::write(root.path().join("project.json"), text).unwrap();
    let manifest = std::fs::read_to_string(root.path().join("manifests/4.json")).unwrap();
    std::fs::write(
        root.path().join("manifests/4.json"),
        manifest.replace("\"version\": 4", "\"version\": 5"),
    )
    .unwrap();
    let different = pull_from(&state, &from, &allowed).await.unwrap_err();
    assert_eq!(different.exit_code(), 4, "{different}");
    assert!(different.to_string().contains("not the v5 this rig took"));
}

#[tokio::test]
async fn a_layout_of_another_format_or_a_bad_hash_is_refused_and_unknown_keys_are_not() {
    let root = tempfile::tempdir().unwrap();
    published(root.path(), 3);
    let from = root.path().to_str().unwrap().to_string();
    let project_json = std::fs::read_to_string(root.path().join("project.json")).unwrap();
    let manifest = std::fs::read_to_string(root.path().join("manifests/3.json")).unwrap();
    let (_dir, state) = rig();

    std::fs::write(
        root.path().join("project.json"),
        project_json.replacen("\"format\": 1", "\"format\": 2", 1),
    )
    .unwrap();
    let other = pull_from(&state, &from, &Options::default())
        .await
        .unwrap_err();
    assert_eq!(other.exit_code(), 4, "{other}");
    assert!(other.to_string().contains("format 2"), "{other}");

    std::fs::write(
        root.path().join("project.json"),
        project_json.replacen("{", "{\n  \"signed_by\": [\"later\"],", 1),
    )
    .unwrap();
    let hash = manifest
        .split("\"sha256\": \"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_string();
    std::fs::write(
        root.path().join("manifests/3.json"),
        manifest.replace(&hash, &hash.to_uppercase()),
    )
    .unwrap();
    let upper = pull_from(&state, &from, &Options::default())
        .await
        .unwrap_err();
    assert_eq!(upper.exit_code(), 4, "{upper}");
    assert!(arrival::read(&state).unwrap().is_none());

    std::fs::write(root.path().join("manifests/3.json"), &manifest).unwrap();
    assert_eq!(
        pull_from(&state, &from, &Options::default())
            .await
            .unwrap()
            .version,
        3,
        "a key it does not know is passed over"
    );
}

#[tokio::test]
async fn a_missing_project_json_is_refused_and_a_missing_manifest_is_waited_out() {
    let root = tempfile::tempdir().unwrap();
    let server = LayoutServer::serve(root.path()).await.unwrap();
    let (_dir, state) = rig();
    let none = pull_from(&state, &server.url, &Options::default())
        .await
        .unwrap_err();
    assert_eq!(none.exit_code(), 4, "{none}");
    assert!(
        none.to_string()
            .starts_with(&format!("There is no published show at {}", server.url)),
        "{none}"
    );

    published(root.path(), 2);
    std::fs::remove_file(root.path().join("manifests/2.json")).unwrap();
    let missing = pull_from(&state, &server.url, &Options::default())
        .await
        .unwrap_err();
    assert_eq!(missing.exit_code(), 75, "{missing}");
    assert!(!state.next().exists(), "nothing changed");
    assert!(!state.delivered().exists());

    // A folder that is not there (a disk not in) is waited out too.
    let gone = root.path().join("not-mounted");
    let unmounted = pull_from(&state, gone.to_str().unwrap(), &Options::default())
        .await
        .unwrap_err();
    assert_eq!(unmounted.exit_code(), 75, "{unmounted}");
}

#[tokio::test]
async fn a_pull_asks_for_project_json_its_manifest_and_blobs_only() {
    let root = tempfile::tempdir().unwrap();
    published(root.path(), 7);
    let server = LayoutServer::serve(root.path()).await.unwrap();
    let (_dir, state) = rig();
    pull_from(&state, &server.url, &Options::default())
        .await
        .unwrap();
    let asked = server.asked();
    assert_eq!(asked[..2], ["project.json", "manifests/7.json"]);
    assert_eq!(asked.len(), 2 + 4);
    for blob in &asked[2..] {
        let hash = blob.strip_prefix("blobs/").unwrap();
        assert!(hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()));
    }
}

#[tokio::test]
async fn a_pull_cut_part_way_says_why_keeps_what_it_has_and_carries_on() {
    let root = tempfile::tempdir().unwrap();
    published(root.path(), 9);
    let server = LayoutServer::serve(root.path()).await.unwrap();
    let total: u64 = Manifest::of_dir(&root.path().join("blobs")).unwrap().size();
    let random = rand::random_range(1..total);
    for cut in [1, total / 3, random, total - 1] {
        let (dir, state) = rig();
        // project.json and the manifest are not counted: they are sent
        // whole before the blobs.
        let documents: u64 = ["project.json", "manifests/9.json"]
            .iter()
            .map(|path| std::fs::metadata(root.path().join(path)).unwrap().len())
            .sum();
        server.cut_after(documents + cut);
        let stopped = pull_from(&state, &server.url, &Options::default())
            .await
            .unwrap_err();
        assert_eq!(stopped.exit_code(), 75, "cut after {cut} bytes: {stopped}");
        assert!(
            stopped.to_string().starts_with("v9 stopped arriving at ")
                && stopped.to_string().contains("the connection dropped at"),
            "{stopped}"
        );
        let status = take::status(&state).unwrap();
        let arrived = status.arrived.clone().unwrap();
        assert!(!arrived.whole);
        assert!(arrived.stopped.is_some());
        assert!(arrived.have_bytes < total);
        assert!(
            crate::deliver::words::lines(&status)
                .iter()
                .any(|line| line.text.starts_with("v9 stopped arriving at")),
        );
        assert!(
            !dir.path().join("mtrack.yaml").exists(),
            "nothing that plays changed"
        );

        let had = arrived.have_bytes;
        let carried = pull_from(&state, &server.url, &Options::default())
            .await
            .unwrap();
        assert_eq!(
            carried.fetched_bytes,
            total - had,
            "only the rest is fetched"
        );
        let status = take::status(&state).unwrap();
        assert_eq!(status.arrived.as_ref().unwrap().stopped, None);
        take_it(&state);
        let expected = tempfile::tempdir().unwrap();
        show(expected.path(), 9);
        same_files(dir.path(), expected.path());
    }
}

#[tokio::test]
async fn credentials_come_from_the_address_netrc_or_configured_headers() {
    let root = tempfile::tempdir().unwrap();
    published(root.path(), 1);
    let server = LayoutServer::serve(root.path()).await.unwrap();
    // Made up each run: a password, with characters an address encodes.
    let password = format!("p@ss word {}", rand::random::<u32>());
    server.require_basic("band", &password);
    let (_dir, state) = rig();
    let refused = pull_from(&state, &server.url, &Options::default())
        .await
        .unwrap_err();
    assert_eq!(refused.exit_code(), 4, "{refused}");
    assert!(refused.to_string().contains("401"), "{refused}");

    let encoded = password.replace('@', "%40").replace(' ', "%20");
    let with_user = server
        .url
        .replacen("http://", &format!("http://band:{encoded}@"), 1);
    pull_from(&state, &with_user, &Options::default())
        .await
        .unwrap();
    assert!(!with_user.is_empty());

    let (_dir, state) = rig();
    let netrc = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(
        netrc.path(),
        format!(
            "machine elsewhere.example login no password no\n\
             machine 127.0.0.1\n  login band\n  password {password}\n"
        ),
    )
    .unwrap();
    let options = Options {
        netrc: Some(netrc.path().to_path_buf()),
        ..Options::default()
    };
    // `.netrc`'s words end at white space: this password can't be given
    // there, which the server tells apart.
    assert_eq!(
        pull_from(&state, &server.url, &options)
            .await
            .unwrap_err()
            .exit_code(),
        4
    );
    let plain = format!("pass{}", rand::random::<u32>());
    server.require_basic("band", &plain);
    std::fs::write(
        netrc.path(),
        format!("machine 127.0.0.1 login band password {plain}\n"),
    )
    .unwrap();
    pull_from(&state, &server.url, &options).await.unwrap();

    let headed = tempfile::tempdir().unwrap();
    published(headed.path(), 1);
    let server = LayoutServer::serve(headed.path()).await.unwrap();
    server.require_header("X-Show-Key", "lanterns");
    let (_dir, state) = rig();
    let options = Options {
        headers: Some("X-Other: 1\nX-Show-Key: lanterns\n".into()),
        ..Options::default()
    };
    pull_from(&state, &server.url, &options).await.unwrap();

    let (_dir, state) = rig();
    std::fs::create_dir_all(state.dir()).unwrap();
    std::fs::write(
        state.sources(),
        format!(
            r#"{{"{}": {{"headers": {{"X-Show-Key": "lanterns"}}}}}}"#,
            server.url
        ),
    )
    .unwrap();
    pull_from(&state, &server.url, &Options::default())
        .await
        .unwrap();
}

#[tokio::test]
async fn a_redirect_is_followed_to_https_or_this_machine_and_carries_no_credentials() {
    let root = tempfile::tempdir().unwrap();
    published(root.path(), 1);
    let target = LayoutServer::serve(root.path()).await.unwrap();
    let empty = tempfile::tempdir().unwrap();
    let first = LayoutServer::serve(empty.path()).await.unwrap();
    first.redirect_to(Some(&target.url.replace("127.0.0.1", "localhost")));
    let (_dir, state) = rig();
    pull_from(&state, &first.url, &Options::default())
        .await
        .unwrap();

    // The headers are the first address's, not where it sends a request
    // on to.
    target.require_header("X-Show-Key", "lanterns");
    let (_dir, state) = rig();
    let options = Options {
        headers: Some("X-Show-Key: lanterns".into()),
        ..Options::default()
    };
    let elsewhere = pull_from(&state, &first.url, &options).await.unwrap_err();
    assert!(elsewhere.to_string().contains("403"), "{elsewhere}");

    first.redirect_to(Some("http://example.invalid/"));
    let plain = pull_from(&state, &first.url, &Options::default())
        .await
        .unwrap_err();
    assert_eq!(plain.exit_code(), 4);
    assert!(plain.to_string().contains("not https"), "{plain}");
}

#[tokio::test]
async fn an_address_that_is_not_one_a_show_is_pulled_from_is_refused() {
    let (_dir, state) = rig();
    let refused = pull_from(
        &state,
        "http://files.example.org/lanterns/",
        &Options::default(),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.exit_code(), 4);
    let other = pull_from(
        &state,
        "ftp://band:secret@files.example.org/",
        &Options::default(),
    )
    .await
    .unwrap_err();
    assert_eq!(other.exit_code(), 4);
    assert!(!other.to_string().contains("secret"), "{other}");
    let query = pull_from(
        &state,
        "https://files.example.org/?key=1",
        &Options::default(),
    )
    .await
    .unwrap_err();
    assert_eq!(query.exit_code(), 4, "{query}");
    let headers = Options {
        headers: Some("Authorization Bearer x".into()),
        ..Options::default()
    };
    let malformed = pull_from(&state, "https://files.example.org/", &headers)
        .await
        .unwrap_err();
    assert!(malformed.to_string().contains(HEADERS_VAR), "{malformed}");
}

#[tokio::test]
async fn a_blob_with_other_bytes_is_refused_and_said() {
    let root = tempfile::tempdir().unwrap();
    published(root.path(), 2);
    let manifest = Manifest::of_dir(&root.path().join("blobs")).unwrap();
    let (name, entry) = manifest.files.iter().next().unwrap();
    let mut bytes = std::fs::read(root.path().join("blobs").join(name)).unwrap();
    bytes[0] ^= 0xff;
    std::fs::write(root.path().join("blobs").join(name), &bytes).unwrap();
    assert_eq!(entry.size, bytes.len() as u64);
    let (_dir, state) = rig();
    let refused = pull_from(&state, root.path().to_str().unwrap(), &Options::default())
        .await
        .unwrap_err();
    assert_eq!(refused.exit_code(), 4, "{refused}");
    assert!(
        refused.to_string().contains("its hash differs"),
        "{refused}"
    );
    assert!(
        arrival::read(&state)
            .unwrap()
            .unwrap()
            .marker
            .stopped
            .is_some()
    );
}

#[test]
fn netrc_gives_the_host_its_own_entry_else_the_default() {
    let text = "default login anyone password guest\n\
                machine files.example.org login band password lanterns\n\
                macdef init\n  machine evil login x password y\n";
    assert_eq!(
        netrc_login(text, "files.example.org"),
        Some(("band".into(), "lanterns".into()))
    );
    assert_eq!(
        netrc_login(text, "other.example.org"),
        Some(("anyone".into(), "guest".into()))
    );
    assert_eq!(netrc_login("machine a login b password c", "evil"), None);
}

#[test]
fn a_path_is_sent_as_its_names_and_credentials_are_read_as_meant() {
    assert_eq!(
        encoded("songs/Hold On/#1?.wav"),
        "songs/Hold%20On/%231%3F.wav"
    );
    assert_eq!(percent_decode("p%40ss%20word"), "p@ss word");
    assert_eq!(percent_decode("100%"), "100%");
    for (address, ok) in [
        ("https://files.example.org/", true),
        ("http://127.0.0.1:47330/", true),
        ("http://[::1]/", true),
        ("http://localhost/", true),
        ("http://files.example.org/", false),
        ("http://127.0.0.1.example.org/", false),
    ] {
        assert_eq!(
            allowed(&reqwest::Url::parse(address).unwrap()),
            ok,
            "{address}"
        );
    }
}
