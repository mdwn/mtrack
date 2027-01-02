// Copyright (C) 2027 Michael Wilson <mike@mdwn.dev>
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
//! A rig with a running player following the stand-in hub
//! ([`crate::standin::hub`]): a studio rig sends versions, and the club rig
//! fetches them, takes its target, and says so.

use std::error::Error;
use std::path::Path;

use mtrack_core::project::{Manifest, file_at, hash_file};

use super::*;
use crate::config;
use crate::deliver::state::StateDir;
use crate::hub::protocol::RigReport;
use crate::hub::sync::pair;
use crate::standin::hub::{SENT_AT, StandIn};
use crate::testutil::eventually;
use crate::testutil::player::{assets_player, to_a_long_song};

type Fallible = Result<(), Box<dyn Error>>;

const CONFIG: &str = "songs: songs\nprofiles:\n  - midi:\n      device: mock-midi-device\n";

fn song(name: &str, note: &str) -> String {
    format!("kind: song\nname: {name}\n# {note}\n")
}

fn write(dir: &Path, path: &str, contents: &str) {
    let file = file_at(dir, path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, contents).unwrap();
}

fn read(dir: &Path, path: &str) -> String {
    std::fs::read_to_string(file_at(dir, path)).unwrap_or_default()
}

/// v1 of the show: two songs.
fn v1(dir: &Path) {
    write(dir, "mtrack.yaml", CONFIG);
    write(dir, "songs/Hold On/song.yaml", &song("Hold On", "v1"));
    write(dir, "songs/Neon/song.yaml", &song("Neon", "v1"));
}

async fn paired(hub: &StandIn, dir: &Path, name: &str) -> Rig {
    let config = dir.join("mtrack.yaml");
    pair(&config, &hub.url, name, |_| hub.approve_all())
        .await
        .unwrap();
    Rig::open(&config).unwrap()
}

/// A hub; the studio, which sends versions; and the club rig, paired, its
/// player running on its project, which took v1 from the hub. The player
/// plays the test assets' songs until a take reloads the project's.
struct Show {
    hub: StandIn,
    studio_dir: tempfile::TempDir,
    studio: Rig,
    club_dir: tempfile::TempDir,
    club: Rig,
    player: Arc<Player>,
}

impl Show {
    async fn start() -> Result<Show, Box<dyn Error>> {
        let hub = StandIn::start("The Lanterns").await;
        let studio_dir = tempfile::tempdir()?;
        v1(studio_dir.path());
        let studio = paired(&hub, studio_dir.path(), "studio").await;
        studio.upload().await?;

        let club_dir = tempfile::tempdir()?;
        v1(club_dir.path());
        let club = paired(&hub, club_dir.path(), "club").await;
        hub.set_target("club", 1);
        let player = assets_player().midi("mock-midi-device").ready().await?;
        let path = club_dir.path().join("mtrack.yaml");
        let cfg = config::Player::deserialize(&path)?;
        player.set_config_store(Arc::new(config::ConfigStore::new(cfg, path)));

        let mut record =
            crate::deliver::record::Delivered::of(Some(1), &Manifest::of_dir(club_dir.path())?);
        record.source = Some(crate::hub::state::SOURCE.to_string());
        record.source_id = Some(hub.revision_id(1));
        record.taken = Some(By::new(Where::Hub));
        record.taken_at = Some(crate::deliver::record::now());
        StateDir::of(club_dir.path()).set_delivered(Some(&record))?;

        let show = Show {
            hub,
            studio_dir,
            studio,
            club_dir,
            club,
            player,
        };
        assert_eq!(show.round().await, Round::default());
        assert_eq!(show.plays().await, Some(1));
        Ok(show)
    }

    /// The studio sends its project with `changes` made: the revision's
    /// number.
    async fn send(&self, changes: &[(&str, String)]) -> u64 {
        for (path, contents) in changes {
            write(self.studio_dir.path(), path, contents);
        }
        match self.studio.upload().await.unwrap() {
            crate::hub::sync::Uploaded::Saved { revision, .. } => revision.number,
            other => panic!("{other:?}"),
        }
    }

    async fn round(&self) -> Round {
        round(&self.club, &self.player).await.unwrap()
    }

    async fn plays(&self) -> Option<u64> {
        self.player.delivery_status().await.unwrap().plays
    }

    fn neon(&self) -> String {
        read(self.club_dir.path(), "songs/Neon/song.yaml")
    }

    fn last_report(&self) -> RigReport {
        self.hub.reports("club").pop().expect("a report")
    }

    fn state(&self) -> StateDir {
        StateDir::of(self.club_dir.path())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_target_set_while_the_rig_was_offline_is_fetched_and_taken_on_reconnect() -> Fallible {
    let show = Show::start().await?;
    let v2 = show
        .send(&[("songs/Neon/song.yaml", song("Neon", "v2"))])
        .await;
    show.hub.set_down(true);
    show.hub.set_target("club", v2);
    assert!(round(&show.club, &show.player).await.is_err());
    assert!(show.neon().contains("v1"), "nothing happens offline");

    show.hub.set_down(false);
    let done = show.round().await;
    assert_eq!(
        done,
        Round {
            fetched: Some(v2),
            took: Some((v2, false)),
            ..Round::default()
        }
    );
    assert!(show.neon().contains("v2"));
    assert_eq!(show.plays().await, Some(v2));

    // The next round tells the hub: it plays v2, taken because the hub
    // said so, and nothing has arrived beyond it.
    show.round().await;
    let report = show.last_report();
    assert_eq!(report.revision, Some(show.hub.revision_id(v2)));
    let taken = report.taken.expect("taken");
    assert_eq!(taken.place, "hub");
    assert_eq!(taken.revision, Some(show.hub.revision_id(v2)));
    assert_eq!(report.arrived, None);
    assert_eq!(report.kept, Some(vec![]));
    assert_eq!(report.waits_for_song, Some(false));
    assert_eq!(report.playing, None);
    assert_eq!(report.declined, None);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_target_set_mid_song_is_taken_on_stop() -> Fallible {
    let show = Show::start().await?;
    let v2 = show
        .send(&[("songs/Neon/song.yaml", song("Neon", "v2"))])
        .await;
    assert_eq!(show.round().await.fetched, Some(v2));
    to_a_long_song(&show.player).await?;
    show.player.play().await?;
    show.hub.set_target("club", v2);

    let done = show.round().await;
    assert_eq!(done.took, Some((v2, true)), "{done:?}");
    assert!(show.neon().contains("v1"), "nothing changes under the song");
    // The hub hears that the rig waits for the song.
    show.round().await;
    let report = show.last_report();
    assert_eq!(report.waits_for_song, Some(true));
    assert_eq!(report.playing.as_deref(), Some("Song 5"));
    assert_eq!(report.revision, Some(show.hub.revision_id(1)));
    let arrived = report.arrived.expect("arrived");
    assert!(arrived.whole);
    assert_eq!(arrived.revision, show.hub.revision_id(v2));

    show.player.stop().await;
    eventually(|| show.neon().contains("v2"), "the take was never made");
    show.round().await;
    let report = show.last_report();
    assert_eq!(
        report.taken.map(|taken| taken.place).as_deref(),
        Some("hub")
    );
    assert_eq!(report.waits_for_song, Some(false));
    Ok(())
}

/// What the rig says of the version that waits.
async fn waits(show: &Show) -> Option<String> {
    let status = show.player.delivery_status().await.unwrap();
    crate::deliver::words::one_line(&status)
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_fetched_while_a_song_plays() -> Fallible {
    let show = Show::start().await?;
    to_a_long_song(&show.player).await?;
    show.player.play().await?;
    let v2 = show
        .send(&[("songs/Neon/song.yaml", song("Neon", "v2"))])
        .await;
    show.hub.set_target("club", v2);
    let waiting = Round {
        waits: true,
        ..Round::default()
    };
    let before = show.hub.downloads();
    for _ in 0..2 {
        assert_eq!(show.round().await, waiting);
    }
    assert_eq!(show.hub.downloads(), before);
    assert_eq!(
        waits(&show).await.as_deref(),
        Some("v2 waits at the hub until Song 5 ends: nothing is fetched while a song plays.")
    );

    show.player.stop().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(show.round().await.took, Some((v2, false)));
    assert_eq!(show.player.delivery_status().await?.fetch_waits, None);
    assert!(show.neon().contains("v2"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_song_started_while_a_file_arrives_stops_it_and_it_carries_on_after() -> Fallible {
    let show = Show::start().await?;
    let neon = song("Neon", &format!("v2{}", " and longer".repeat(400)));
    let half = (neon.len() / 2) as u64;
    let v2 = show.send(&[("songs/Neon/song.yaml", neon.clone())]).await;
    show.hub.set_target("club", v2);
    let file = hash_file(&show.studio_dir.path().join("songs/Neon/song.yaml"))?.sha256;
    show.hub
        .corrupt(&file, crate::standin::hub::Corruption::Stall);
    to_a_long_song(&show.player).await?;

    let staged = show.state().pulling().join(&file);
    let (done, played) = tokio::join!(show.round(), async {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while std::fs::metadata(&staged).map_or(0, |m| m.len()) < half {
            assert!(tokio::time::Instant::now() < deadline, "half never came");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        show.player
            .play()
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    });
    played?;
    assert!(done.waits, "{done:?}");
    assert_eq!((done.fetched, done.took), (None, None));
    let said = waits(&show).await.unwrap();
    assert!(
        said.starts_with("v2 waits at 0.0 of 0.0 MB until Song 5 ends"),
        "{said}"
    );
    let arrived = show
        .last_report()
        .arrived
        .expect("the hub hears how much came");
    assert!(!arrived.whole && arrived.have_bytes > 0, "{arrived:?}");

    show.player.stop().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    show.hub.uncorrupt(&file);
    assert_eq!(show.round().await.took, Some((v2, false)));
    assert_eq!(
        show.hub.ranges(),
        [(file, half)],
        "only the rest was asked for"
    );
    assert_eq!(show.neon(), neon);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_followed_hubs_version_comes_by_itself_once_the_song_has_ended() -> Fallible {
    let show = Show::start().await?;
    to_a_long_song(&show.player).await?;
    show.player.play().await?;
    let v2 = show
        .send(&[("songs/Neon/song.yaml", song("Neon", "v2"))])
        .await;
    show.hub.set_target("club", v2);
    let following = start(
        show.player.clone(),
        show.club_dir.path().join("mtrack.yaml"),
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while show.player.delivery_status().await?.fetch_waits != Some(v2) {
        assert!(tokio::time::Instant::now() < deadline, "never waited");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(show.neon().contains("v1"));

    show.player.stop().await;
    // Well before the next five-minute round.
    let deadline = tokio::time::Instant::now() + IDLE_FOR + Duration::from_secs(20);
    while !show.neon().contains("v2") {
        assert!(tokio::time::Instant::now() < deadline, "never came");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    following.abort();
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_target_set_before_its_arrival_is_whole_is_taken_once_it_is_and_not_before() -> Fallible {
    let show = Show::start().await?;
    let neon = song("Neon", &format!("v2{}", " and longer".repeat(40)));
    let v2 = show.send(&[("songs/Neon/song.yaml", neon.clone())]).await;
    let held = hash_file(&show.studio_dir.path().join("songs/Neon/song.yaml"))?.sha256;
    show.hub.withhold(&held);
    show.hub.set_target("club", v2);

    let stopped = round(&show.club, &show.player).await.unwrap_err();
    assert!(
        stopped.to_string().contains("v2 stopped arriving"),
        "{stopped}"
    );
    assert!(
        stopped
            .to_string()
            .ends_with("It carries on by itself when it can."),
        "{stopped}"
    );
    assert!(show.neon().contains("v1"));
    assert_eq!(show.plays().await, Some(1));
    let report = show.last_report();
    let arrived = report.arrived.expect("arrived");
    assert_eq!(arrived.revision, show.hub.revision_id(v2));
    assert!(!arrived.whole);
    assert!(arrived.have_bytes < arrived.total_bytes, "{arrived:?}");

    show.hub.release(&held);
    let done = show.round().await;
    assert_eq!(done.took, Some((v2, false)), "{done:?}");
    assert_eq!(show.neon(), neon);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_newest_is_fetched_and_only_a_take_at_the_rig_takes_it() -> Fallible {
    let show = Show::start().await?;
    // Hold On edited from a phone, before v2 arrives.
    let recorder = crate::deliver::changes::Recorder::start(show.club_dir.path());
    write(
        show.club_dir.path(),
        "songs/Hold On/song.yaml",
        &song("Hold On", "edited at soundcheck"),
    );
    recorder.finish(&By {
        place: Where::Phone,
        device: Some("Moose's iPhone".into()),
    });
    let v2 = show
        .send(&[
            ("songs/Hold On/song.yaml", song("Hold On", "v2")),
            ("songs/Neon/song.yaml", song("Neon", "v2")),
        ])
        .await;

    let done = show.round().await;
    assert_eq!(
        done,
        Round {
            fetched: Some(v2),
            took: None,
            ..Round::default()
        },
        "the target is still v1"
    );
    assert_eq!(show.plays().await, Some(1));
    let report = show.last_report();
    let arrived = report.arrived.expect("arrived");
    assert!(arrived.whole);
    assert_eq!(arrived.revision, show.hub.revision_id(v2));
    let kept = report.kept.expect("kept");
    assert_eq!(kept.len(), 1);
    assert_eq!(
        (
            kept[0].unit.as_str(),
            kept[0].name.as_deref(),
            kept[0].place.as_str(),
            kept[0].device.as_deref()
        ),
        (
            "songs/Hold On",
            Some("Hold On"),
            "phone",
            Some("Moose's iPhone")
        )
    );
    let status = show.player.delivery_status().await?;
    let said = status.arrived.expect("arrived");
    assert_eq!(said.source, "the hub");
    assert_eq!(said.sent.as_deref(), Some(SENT_AT));
    assert_eq!(said.by.as_deref(), Some("studio"));

    // A round more changes nothing.
    assert_eq!(show.round().await, Round::default());

    // Taken at the rig, from the web page: the hub hears it, and the
    // rig's target follows.
    show.player.take(By::new(Where::Web)).await?;
    assert!(show.neon().contains("v2"));
    assert!(read(show.club_dir.path(), "songs/Hold On/song.yaml").contains("soundcheck"));
    assert_eq!(show.round().await, Round::default());
    let report = show.last_report();
    let taken = report.taken.expect("taken");
    assert_eq!(
        (taken.place.as_str(), taken.revision),
        ("web", Some(show.hub.revision_id(v2)))
    );
    assert_eq!(report.kept.map(|kept| kept.len()), Some(1));
    assert_eq!(show.hub.target("club"), Some(v2));
    Ok(())
}

/// v2, the club rig's new target, waits for the song playing to end; then
/// someone at the rig cancels that take. Its number.
async fn cancelled_at_the_rig(show: &Show) -> Result<u64, Box<dyn Error>> {
    let v2 = show
        .send(&[("songs/Neon/song.yaml", song("Neon", "v2"))])
        .await;
    assert_eq!(show.round().await.fetched, Some(v2));
    to_a_long_song(&show.player).await?;
    show.player.play().await?;
    show.hub.set_target("club", v2);
    assert_eq!(show.round().await.took, Some((v2, true)));
    assert_eq!(show.player.cancel_take(By::new(Where::Web)).await, Some(v2));
    Ok(v2)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_take_cancelled_at_the_rig_is_said_and_moves_its_target_back() -> Fallible {
    let show = Show::start().await?;
    let v2 = cancelled_at_the_rig(&show).await?;

    assert_eq!(show.round().await, Round::default());
    let said = show.hub.reports("club");
    let declined = said
        .iter()
        .find_map(|report| report.declined.clone())
        .expect("declined");
    assert_eq!(
        (declined.revision, declined.place.as_str()),
        (show.hub.revision_id(v2), "web")
    );
    assert_eq!(show.hub.target("club"), Some(1), "the target went back");
    assert_eq!(show.round().await, Round::default());
    assert_eq!(show.last_report().declined, None, "said until it was heard");

    show.player.stop().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(show.round().await, Round::default());
    assert!(show.neon().contains("v1"), "v2 waits, not taken");
    assert_eq!(show.plays().await, Some(1));

    // Taken in the hub again, it is.
    show.hub.set_target("club", v2);
    assert_eq!(show.round().await.took, Some((v2, false)));
    assert!(show.neon().contains("v2"));
    assert!(arrival::not_now(&show.state())?.is_none());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn not_now_holds_against_a_hub_that_leaves_the_target_where_it_was() -> Fallible {
    let show = Show::start().await?;
    show.hub.targets_stay();
    cancelled_at_the_rig(&show).await?;
    show.player.stop().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    for _ in 0..2 {
        assert_eq!(show.round().await, Round::default());
    }
    assert_eq!(show.plays().await, Some(1));
    assert!(show.last_report().declined.is_some());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hub_that_names_no_newest_has_its_target_fetched_alone() -> Fallible {
    let show = Show::start().await?;
    show.hub.without_newest();
    let v2 = show
        .send(&[("songs/Neon/song.yaml", song("Neon", "v2"))])
        .await;
    assert_eq!(show.round().await, Round::default());
    assert!(!show.state().next().exists(), "nothing fetched");

    show.hub.set_target("club", v2);
    assert_eq!(
        show.round().await,
        Round {
            fetched: Some(v2),
            took: Some((v2, false)),
            ..Round::default()
        }
    );
    let status = show.player.delivery_status().await?;
    assert_eq!(status.plays, Some(v2));
    assert_eq!(
        Manifest::of_dir(show.club_dir.path())?,
        Manifest::of_dir(show.studio_dir.path())?
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_arrival_from_elsewhere_is_not_replaced_by_the_hubs() -> Fallible {
    let show = Show::start().await?;
    let next = show.state().next();
    write(&next, "mtrack.yaml", CONFIG);
    write(
        &next,
        "songs/Neon/song.yaml",
        &song("Neon", "from a USB stick"),
    );
    write(
        &next,
        ".arrival.json",
        r#"{"format": 1, "version": 40, "source": "/media/usb"}"#,
    );
    show.send(&[("songs/Neon/song.yaml", song("Neon", "v2"))])
        .await;
    assert_eq!(show.round().await, Round::default());
    assert_eq!(
        read(&next, "songs/Neon/song.yaml"),
        song("Neon", "from a USB stick")
    );
    assert_eq!(show.last_report().arrived, None, "not the hub's");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_following_rig_takes_its_target_on_start_and_tells_the_hub_of_an_undo_at_once() -> Fallible
{
    let show = Show::start().await?;
    let v2 = show
        .send(&[("songs/Neon/song.yaml", song("Neon", "v2"))])
        .await;
    show.hub.set_target("club", v2);
    let following = start(
        show.player.clone(),
        show.club_dir.path().join("mtrack.yaml"),
    );
    eventually(
        || show.neon().contains("v2"),
        "the target was not taken on start",
    );
    let hub = &show.hub;
    let told = |number: u64| {
        let id = hub.revision_id(number);
        move || hub.reports("club").last().and_then(|r| r.revision.clone()) == Some(id.clone())
    };
    eventually(told(v2), "the take was not told");

    // Undone at the rig, well within the five minutes: the hub hears it,
    // and the target follows the rig back.
    show.player.undo_take().await?;
    eventually(told(1), "the undo was not told");
    assert_eq!(show.hub.target("club"), Some(1));
    assert!(show.neon().contains("v1"));
    following.abort();
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_paired_while_its_player_runs_is_followed_at_once_and_so_is_another_pairing()
-> Fallible {
    let show = Show::start().await?;
    let config = show.club_dir.path().join("mtrack.yaml");
    let pairing = show.state().hub().join("rig.json");
    std::fs::remove_file(&pairing)?;
    let following = start(show.player.clone(), config.clone());
    tokio::time::sleep(PAIRING_EVERY * 5).await;
    let reports = |rig: &str| show.hub.reports(rig).len();

    pair(&config, &show.hub.url, "foyer", |_| show.hub.approve_all()).await?;
    eventually(|| reports("foyer") > 0, "the pairing was not taken up");

    // Paired again, as another rig: no round is due for minutes.
    pair(&config, &show.hub.url, "stage", |_| show.hub.approve_all()).await?;
    eventually(|| reports("stage") > 0, "the second pairing was not");

    // Not paired any more: nothing is asked of anyone.
    std::fs::remove_file(&pairing)?;
    tokio::time::sleep(PAIRING_EVERY * 5).await;
    let before = reports("stage");
    tokio::time::sleep(PAIRING_EVERY * 5).await;
    assert_eq!(reports("stage"), before);
    following.abort();
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_version_taken_at_the_rig_from_elsewhere_holds_the_target_back_until_the_hub_names_another()
-> Fallible {
    let show = Show::start().await?;
    let v2 = show
        .send(&[("songs/Neon/song.yaml", song("Neon", "v2"))])
        .await;
    // v40 carried in on a USB stick, and taken on the web page.
    let next = show.state().next();
    v1(&next);
    write(
        &next,
        "songs/Neon/song.yaml",
        &song("Neon", "from a USB stick"),
    );
    write(
        &next,
        ".arrival.json",
        r#"{"format": 1, "version": 40, "source": "/media/usb"}"#,
    );
    show.player.take(By::new(Where::Web)).await?;
    assert_eq!(show.plays().await, Some(40));

    // The hub still names v1, which it can't know the rig moved off.
    let done = show.round().await;
    assert_eq!(
        done,
        Round {
            fetched: Some(v2),
            took: None,
            ..Round::default()
        },
        "the newest arrives; the old target is not taken"
    );
    assert!(show.neon().contains("from a USB stick"));
    let report = show.hub.reports("club").into_iter().next_back().unwrap();
    assert_eq!(report.revision, None, "not a version the hub has");
    assert_eq!(
        report.taken.map(|taken| taken.place).as_deref(),
        Some("web")
    );
    assert_eq!(show.round().await, Round::default());

    // Once someone takes a version for it in the hub, the rig follows.
    show.hub.set_target("club", v2);
    assert_eq!(show.round().await.took, Some((v2, false)));
    assert!(show.neon().contains("v2"));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_undo_at_the_rig_back_to_a_version_from_elsewhere_holds_the_target_back() -> Fallible {
    let show = Show::start().await?;
    let v2 = show
        .send(&[("songs/Neon/song.yaml", song("Neon", "v2"))])
        .await;
    let next = show.state().next();
    v1(&next);
    write(
        &next,
        "songs/Neon/song.yaml",
        &song("Neon", "from a USB stick"),
    );
    write(
        &next,
        ".arrival.json",
        r#"{"format": 1, "version": 40, "source": "/media/usb"}"#,
    );
    show.player.take(By::new(Where::Web)).await?;
    show.round().await;

    // Taken in the hub, and carried out; then undone at the rig, back to
    // the version the hub can't name, so the hub's target stays.
    show.hub.set_target("club", v2);
    assert_eq!(show.round().await.took, Some((v2, false)));
    show.player.undo_take().await?;
    assert!(show.neon().contains("from a USB stick"));

    for _ in 0..2 {
        assert_eq!(show.round().await.took, None, "the undo was carried back");
    }
    assert!(show.neon().contains("from a USB stick"));
    assert_eq!(show.hub.target("club"), Some(v2));

    // Once someone takes a version for it in the hub again, the rig follows.
    let v3 = show
        .send(&[("songs/Neon/song.yaml", song("Neon", "v3"))])
        .await;
    show.hub.set_target("club", v3);
    assert_eq!(show.round().await.took, Some((v3, false)));
    Ok(())
}

#[test]
fn a_failed_round_is_tried_again_soon_and_then_less_often() {
    let waits: Vec<u64> = (0..6).map(|failed| wait_after(failed).as_secs()).collect();
    assert_eq!(waits, [300, 30, 60, 120, 240, 300]);
    assert_eq!(wait_after(u32::MAX), EVERY);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_status_read_while_a_command_holds_the_project_says_what_was_last_read() -> Fallible {
    let show = Show::start().await?;
    let before = show.player.delivery_status().await?;
    // A take checking a large arrival holds the project longer than a read
    // waits.
    let state = show.state();
    let held = tokio::task::spawn_blocking(move || state.lock()).await??;
    let during = show.player.delivery_status().await?;
    assert_eq!(during.taken, before.taken);
    assert_eq!(during.arrived, before.arrived);
    drop(held);
    Ok(())
}
