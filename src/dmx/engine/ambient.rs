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

//! Ambient light: the show the rig plays while no song is.
//!
//! The player says when it goes idle ([`Engine::idle_ambient`]); once the
//! delay is up the effects loop fades from whatever is lit into the ambient
//! show, on the wall clock. A song with lights of its own fades out of it
//! ([`Engine::leave_ambient`]); a song without leaves it playing.
//!
//! Ambient plays in an engine of its own, an overlay over the main one
//! crossed with its frame at the overlay's level. So it can hold over a song
//! whose show runs on underneath ([`AmbientMode::On`]), and fade back to
//! that show at the point it has reached.

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use tracing::{error, info};

pub use super::ambient_mode::AmbientMode;
use super::{Engine, timeline::Fired};
use crate::{
    config::ambient::{PlaylistAmbient, ResolvedAmbient},
    lighting::{
        EffectEngine,
        effects::{DmxCommand, EffectError},
        engine::StopScope,
        parser::LightShow,
        timeline::LightingTimeline,
    },
};

/// Ambient light ready to play: its settings and its parsed shows.
#[derive(Clone)]
pub(super) struct LoadedAmbient {
    settings: ResolvedAmbient,
    path: PathBuf,
    /// The file as read, to tell an edited show from the same one.
    content: String,
    shows: Vec<LightShow>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Phase {
    /// Not playing, nor waiting to (though it may still be fading out).
    #[default]
    Off,
    /// Waiting to fade in at `at`.
    Pending { at: Instant },
    /// Playing, or fading in.
    Playing,
}

/// What the engine's ambient light is doing.
#[derive(Default)]
pub(super) struct AmbientState {
    /// The ambient light the player's settings and the playlist's give.
    ambient: Option<LoadedAmbient>,
    phase: Phase,
    mode: AmbientMode,
    stage: Stage,
}

/// What is under ambient light: what it covers, and what it leaves as it
/// goes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Stage {
    /// Between songs, the last song's frame, as it was left.
    #[default]
    LastFrame,
    /// Between songs, the last song's frame gone: ambient fading out leaves
    /// the stage dark.
    Dark,
    /// A song with lights of its own, playing (or paused).
    Song,
}

/// Ambient light's `fade_out`, or the default with none to play.
fn fade_out(ambient: Option<&LoadedAmbient>) -> Duration {
    ambient.map_or(crate::config::ambient::DEFAULT_AMBIENT_FADE_OUT, |a| {
        a.settings.fade_out
    })
}

/// What ambient light is doing, for status.
#[derive(Clone, Debug, PartialEq)]
pub struct AmbientStatus {
    /// The show file.
    pub show: PathBuf,
    /// `pending` (waiting out its delay) or `playing`.
    pub state: &'static str,
}

/// Ambient light's mode and what it is doing, for status: present whatever
/// the mode, so a surface can show it.
#[derive(Clone, Debug, PartialEq)]
pub struct AmbientReport {
    pub mode: AmbientMode,
    /// The show file, when there is one to play.
    pub show: Option<PathBuf>,
    /// `playing`, `pending` (waiting out its delay), `off`, or
    /// `unavailable` (on, with no show to play: none configured, or it does
    /// not load).
    pub state: &'static str,
}

/// An ambient level fading from `from` to `to` over `over`, from `started`.
#[derive(Clone, Copy, Debug)]
struct Level {
    from: f64,
    to: f64,
    started: Instant,
    over: Duration,
}

impl Level {
    /// The level at `now`, 0.0 to 1.0: `to` once the fade is over.
    fn at(&self, now: Instant) -> f64 {
        let progress = crate::section_loop::crossfade_progress(
            now.saturating_duration_since(self.started),
            self.over,
        )
        .min(1.0);
        crate::lighting::channels::lerp(self.from, self.to, progress)
    }

    /// Fades on from where it is now to `to`, at the pace of a whole fade
    /// lasting `full`: a fade turned back part way takes as long to return
    /// as it had run.
    fn toward(&mut self, now: Instant, to: f64, full: Duration) {
        let from = self.at(now);
        *self = Level {
            from,
            to,
            started: now,
            over: full.mul_f64((to - from).abs()),
        };
    }
}

/// Ambient light playing over the main engine: its own engine and timeline
/// on the wall clock, crossed with what is under it at its level.
pub(super) struct Overlay {
    ambient: LoadedAmbient,
    engine: EffectEngine,
    timeline: LightingTimeline,
    /// The start of this pass of the show.
    started: Instant,
    /// How long one pass lasts (zero for a show that does not loop).
    length: Duration,
    level: Level,
    /// The ambient show this one replaced, still under it while it fades in.
    inner: Option<Box<Overlay>>,
    /// The instant its time was last moved on to: the frame renders there
    /// too, so the frame and its cues agree on where the show is (rendered
    /// a moment later, a frame could fall past the show's end before the
    /// show started again, and go dark).
    frame: Instant,
}

impl Overlay {
    fn new(ambient: LoadedAmbient, mut engine: EffectEngine, now: Instant) -> Overlay {
        let mut timeline = LightingTimeline::new(ambient.shows.clone());
        let length = timeline.show_end();
        timeline.start();
        engine.set_tempo_map(timeline.tempo_map().cloned());
        let level = Level {
            from: 0.0,
            to: 1.0,
            started: now,
            over: ambient.settings.fade_in,
        };
        Overlay {
            ambient,
            engine,
            timeline,
            started: now,
            length,
            level,
            inner: None,
            frame: now,
        }
    }

    /// Moves this overlay's time to `now` -- starting the show again at its
    /// end, as a looping song does -- and an inner one's, collecting what
    /// they fire: this one's first.
    fn advance(&mut self, now: Instant, out: &mut Vec<Fired>) {
        self.frame = now;
        let mut elapsed = now.saturating_duration_since(self.started);
        let mut restart = None;
        if !self.length.is_zero() && elapsed >= self.length {
            let passes = (elapsed.as_nanos() / self.length.as_nanos()) as u32;
            self.started += self.length * passes;
            elapsed = now.saturating_duration_since(self.started);
            // Its first cues fire before this frame renders. Its own show
            // only: the MIDI DMX store is every engine's.
            restart = Some(super::timeline::Restart::Due(
                self.timeline.start_at(elapsed),
                Box::new(self.engine.scratch(StopScope::Show)),
            ));
        }
        let update = self.timeline.update(elapsed);
        let epoch = self.timeline.epoch();
        out.push(match restart {
            Some(history) => Fired::restarted(epoch, history, update),
            None => Fired::new(epoch, update),
        });
        if let Some(inner) = self.inner.as_mut() {
            inner.advance(now, out);
        }
    }

    /// The engine of the overlay, this one or an inner one, whose timeline
    /// is armed as `epoch`.
    fn engine_of(&mut self, epoch: u64) -> Option<&mut EffectEngine> {
        if self.timeline.epoch() == epoch {
            return Some(&mut self.engine);
        }
        self.inner.as_mut().and_then(|inner| inner.engine_of(epoch))
    }

    /// This overlay's frame crossed over `under` (the commands below it and
    /// the engine showing them) at its level, with an inner overlay crossed
    /// in between; what the rig shows is left as this engine's shown state.
    /// The inner overlay goes once this one is all the way in.
    fn render_over(
        &mut self,
        dt: Duration,
        under: &[DmxCommand],
        under_engine: &EffectEngine,
    ) -> Result<Vec<DmxCommand>, EffectError> {
        // Each overlay at the instant its own time was moved on to (an
        // outer one raised since may have been made later).
        let Overlay {
            engine,
            inner,
            level,
            started,
            frame,
            ..
        } = self;
        let now = *frame;
        let (base, base_engine): (Cow<[DmxCommand]>, &EffectEngine) = match inner.as_deref_mut() {
            Some(inner) => {
                let commands = inner.render_over(dt, under, under_engine)?;
                (Cow::Owned(commands), &inner.engine)
            }
            None => (Cow::Borrowed(under), under_engine),
        };
        let t = level.at(now);
        let own = engine
            .update(dt, Some(now.saturating_duration_since(*started)))?
            .to_vec();
        let blended = super::pass::cross(&base, base_engine, engine, &own, t);
        if t >= 1.0 {
            self.inner = None;
        }
        Ok(blended)
    }

    /// Faded all the way out: its last frame is rendered, and it can go.
    fn faded_out(&self, now: Instant) -> bool {
        self.level.to <= 0.0 && self.level.at(now) <= 0.0
    }

    /// Takes the main engine's rig, as this one's inner overlay does.
    fn adopt_rig(&mut self, main: &EffectEngine) {
        self.engine.adopt_rig(main);
        if let Some(inner) = self.inner.as_mut() {
            inner.adopt_rig(main);
        }
    }
}

impl Engine {
    /// The player has gone idle: play the ambient light the player's
    /// settings and `playlist`'s give, once its delay is up -- or at once,
    /// with `hold` false (at startup, or on a playlist switch). Ambient
    /// already playing plays on if nothing about it changed, and crosses
    /// into the new show if it did. With no ambient light, any playing fades
    /// out. Mode `On` skips the delay; mode `Off` plays nothing.
    pub fn idle_ambient(&self, playlist: Option<&PlaylistAmbient>, hold: bool) {
        let loaded = self.load_ambient(playlist);
        // The rebuild lock before the ambient state's (see
        // `Engine::rebuilding`): going dark swaps the main engine, and must
        // not wait on a rebuild holding this state -- which the effects loop
        // would then wait on.
        let rebuilding = self.rebuilding();
        let mut state = self.ambient.lock();
        if state.stage == Stage::Song {
            state.stage = Stage::LastFrame;
        }
        let now = Instant::now();
        match (state.mode, state.phase, loaded) {
            (AmbientMode::Off, _, loaded) => {
                // Off is dark between songs: what the last song left fades
                // out rather than holding. A loop break's fade going out over
                // it -- a graceful ending's, or a vamp's under the song
                // stopped -- goes on at its own length, since it crosses out
                // over everything after it.
                self.darken_stage(&rebuilding, &mut state, fade_out(loaded.as_ref()));
                state.phase = Phase::Off;
                state.ambient = loaded;
            }
            (AmbientMode::On, _, Some(loaded)) | (_, Phase::Playing, Some(loaded)) => {
                // The same show plays on; another crosses in.
                self.raise_overlay(&loaded, now);
                state.phase = Phase::Playing;
                state.ambient = Some(loaded);
            }
            (_, Phase::Playing, None) | (AmbientMode::On, _, None) => {
                info!("Ambient light fades out: none here.");
                self.lower_overlay(&rebuilding, &mut state, now);
                state.phase = Phase::Off;
                state.ambient = None;
            }
            (AmbientMode::Auto, _, Some(loaded)) => {
                let delay = if hold {
                    loaded.settings.delay
                } else {
                    Duration::ZERO
                };
                // Already waiting: the earlier of the two.
                let at = match state.phase {
                    Phase::Pending { at } => at.min(now + delay),
                    _ => now + delay,
                };
                state.phase = Phase::Pending { at };
                state.ambient = Some(loaded);
            }
            (AmbientMode::Auto, _, None) => {
                state.phase = Phase::Off;
                state.ambient = None;
            }
        }
    }

    /// The player stopped, by a stop or because an output failed and every
    /// output stopped with it: ambient light as [`Engine::idle_ambient`],
    /// but with none to go to, the stage goes dark over the default fade
    /// rather than holding the stopped song's look (design/audit.md).
    /// A song that ends by itself holds its last frame.
    pub fn stop_ambient(&self, playlist: Option<&PlaylistAmbient>, hold: bool) {
        self.idle_ambient(playlist, hold);
        let rebuilding = self.rebuilding();
        let mut state = self.ambient.lock();
        // Off darkened already, over its own fade; Auto and On with nothing
        // to play leave the stopped song's look until this.
        if state.mode != AmbientMode::Off && state.phase == Phase::Off && state.ambient.is_none() {
            self.darken_stage(&rebuilding, &mut state, fade_out(None));
        }
    }

    /// A stop, pause or seek cuts a loop break's fade short: the looping
    /// song's lights go the rest of the way out over ambient's `fade_out`,
    /// if that is sooner, rather than holding what they lit that nothing
    /// after them does.
    pub fn cut_break_fade_lights(&self) {
        let fade = fade_out(self.ambient.lock().ambient.as_ref());
        self.hurry_break_fade(fade);
    }

    /// A song with lights of its own is starting: ambient light playing
    /// fades out under its show, over its `fade_out`, and any waiting is
    /// called off -- unless the mode is `On`, which holds it over the song.
    /// Returns whether ambient was playing.
    pub(super) fn leave_ambient(&self) -> bool {
        // The rebuild lock before the ambient state's (see
        // `Engine::rebuilding`): going dark swaps the main engine, and must
        // not wait on a rebuild holding this state -- which the effects loop
        // would then wait on.
        let rebuilding = self.rebuilding();
        let mut state = self.ambient.lock();
        state.stage = Stage::Song;
        let was_playing = state.phase == Phase::Playing;
        if state.mode == AmbientMode::On {
            return was_playing;
        }
        if was_playing {
            self.lower_overlay(&rebuilding, &mut state, Instant::now());
        }
        state.phase = Phase::Off;
        was_playing
    }

    /// Sets ambient light's mode. `On` fades ambient in now, over its
    /// `fade_in`, and holds it over any song; `Off` fades it out, over its
    /// `fade_out`, to dark between songs and to the song's show during one;
    /// `Auto` goes back to playing it between songs, crossing back to a
    /// song playing under it.
    pub fn set_ambient_mode(&self, mode: AmbientMode) {
        // The rebuild lock before the ambient state's (see
        // `Engine::rebuilding`): going dark swaps the main engine, and must
        // not wait on a rebuild holding this state -- which the effects loop
        // would then wait on.
        let rebuilding = self.rebuilding();
        let mut state = self.ambient.lock();
        info!(mode = mode.as_str(), "Ambient light mode set.");
        state.mode = mode;
        let now = Instant::now();
        match mode {
            AmbientMode::On => {
                if let Some(ambient) = state.ambient.clone() {
                    self.raise_overlay(&ambient, now);
                    state.phase = Phase::Playing;
                }
            }
            AmbientMode::Off => {
                // Between songs with no ambient up -- still waiting out its
                // delay, or none to play -- the stage goes dark too, as Off
                // is.
                if !self.lower_overlay(&rebuilding, &mut state, now) {
                    let fade = fade_out(state.ambient.as_ref());
                    self.darken_stage(&rebuilding, &mut state, fade);
                }
                state.phase = Phase::Off;
            }
            AmbientMode::Auto if state.stage == Stage::Song => {
                self.lower_overlay(&rebuilding, &mut state, now);
                state.phase = Phase::Off;
            }
            AmbientMode::Auto => {
                // Between songs: ambient, as when the player goes idle.
                if state.phase == Phase::Off && state.ambient.is_some() {
                    state.phase = Phase::Pending { at: now };
                }
            }
        }
    }

    /// Whether the stage has gone dark between songs.
    #[cfg(test)]
    pub(crate) fn gone_dark(&self) -> bool {
        self.ambient.lock().stage == Stage::Dark
    }

    pub fn ambient_mode(&self) -> AmbientMode {
        self.ambient.lock().mode
    }

    pub(super) fn ambient_playing(&self) -> bool {
        self.ambient.lock().phase == Phase::Playing
    }

    /// What ambient light is doing, if anything.
    pub fn ambient_status(&self) -> Option<AmbientStatus> {
        let state = self.ambient.lock();
        let state_name = match state.phase {
            Phase::Off => return None,
            Phase::Pending { .. } => "pending",
            Phase::Playing => "playing",
        };
        state.ambient.as_ref().map(|a| AmbientStatus {
            show: a.path.clone(),
            state: state_name,
        })
    }

    /// Ambient light's mode and what it is doing.
    pub fn ambient_report(&self) -> AmbientReport {
        let state = self.ambient.lock();
        let state_name = match state.phase {
            // On, and still off: there is no show to play.
            Phase::Off if state.mode == AmbientMode::On => "unavailable",
            Phase::Off => "off",
            Phase::Pending { .. } => "pending",
            Phase::Playing => "playing",
        };
        AmbientReport {
            mode: state.mode,
            show: state.ambient.as_ref().map(|a| a.path.clone()),
            state: state_name,
        }
    }

    /// One effects-loop tick of ambient light, before the frame renders:
    /// start it once its delay is up, move its time on, and once it is all
    /// that shows between songs, clear what it covers.
    pub(super) fn tick_ambient(&self) {
        let mut state = self.ambient.lock();
        let now = Instant::now();
        if let Phase::Pending { at } = state.phase
            && now >= at
        {
            match state.ambient.clone() {
                Some(ambient) => {
                    self.raise_overlay(&ambient, now);
                    state.phase = Phase::Playing;
                }
                None => state.phase = Phase::Off,
            }
        }
        self.advance_overlay(now);
        if state.phase == Phase::Playing && state.stage == Stage::LastFrame {
            let full = self
                .ambient_overlay
                .lock()
                .as_ref()
                .is_some_and(|o| o.level.at(now) >= 1.0);
            // The effects loop never waits on a show rebuild: with one under
            // way, this goes at a later tick.
            let rebuilding = full.then(|| self.try_rebuilding()).flatten();
            if let Some(rebuilding) = rebuilding {
                // A loop break's fade going out goes on at its own length:
                // ambient covers only what it lights, and what it does not
                // is still fading in view.
                self.release_song_rebuilding(
                    &rebuilding,
                    super::playback::Release::Dark {
                        fade: Duration::ZERO,
                        floor: false,
                    },
                );
                state.stage = Stage::Dark;
            }
        }
    }

    /// Renders ambient light over the main engine's frame `under`, when it
    /// is playing or fading, and leaves what the rig shows -- the blend --
    /// on the main engine for the web UI and `get_fixture_state`. `None`
    /// when there is no ambient to cross in.
    pub(super) fn render_ambient(
        &self,
        effect_engine: &mut EffectEngine,
        dt: Duration,
        under: &[DmxCommand],
    ) -> Result<Option<Vec<DmxCommand>>, EffectError> {
        let mut overlay = self.ambient_overlay.lock();
        let Some(o) = overlay.as_mut() else {
            return Ok(None);
        };
        // At the instant its time was moved on to this frame, not a moment
        // later.
        let now = o.frame;
        let blended = o.render_over(dt, under, effect_engine)?;
        effect_engine.set_shown(Some((
            o.engine.shown_fixture_states().clone(),
            o.engine.shown_poses().clone(),
        )));
        if o.faded_out(now) {
            *overlay = None;
        }
        Ok(Some(blended))
    }

    /// The main engine's rig changed (a venue registration): ambient's
    /// engine follows it.
    pub(super) fn ambient_follows_rig(&self, main: &EffectEngine) {
        if let Some(o) = self.ambient_overlay.lock().as_mut() {
            o.adopt_rig(main);
        }
    }

    /// Fades ambient in to `ambient`: the overlay playing it rises from
    /// where it is, or a new one crosses in over whatever plays, over its
    /// `fade_in`.
    fn raise_overlay(&self, ambient: &LoadedAmbient, now: Instant) {
        if let Some(o) = self
            .ambient_overlay
            .lock()
            .as_mut()
            .filter(|o| o.ambient.same_as(ambient))
        {
            o.level.toward(now, 1.0, ambient.settings.fade_in);
            return;
        }
        info!(show = %ambient.path.display(), "Ambient light fades in.");
        // Locked in the effects loop's order: the engine, then the overlay.
        let engine = self.effect_engine.lock().sibling();
        let mut fresh = Overlay::new(ambient.clone(), engine, now);
        let mut overlay = self.ambient_overlay.lock();
        fresh.inner = overlay.take().map(Box::new);
        *overlay = Some(fresh);
    }

    /// Fades ambient out from where it is, over its `fade_out`. Between
    /// songs, the stage goes dark with it. Returns whether there was
    /// ambient to fade.
    fn lower_overlay(
        &self,
        rebuilding: &super::timeline::Rebuilding,
        state: &mut AmbientState,
        now: Instant,
    ) -> bool {
        let fade = {
            let mut overlay = self.ambient_overlay.lock();
            let Some(o) = overlay.as_mut() else {
                return false;
            };
            let fade = o.ambient.settings.fade_out;
            o.level.toward(now, 0.0, fade);
            fade
        };
        self.darken_stage(rebuilding, state, fade);
        true
    }

    /// Between songs, takes the stage dark over `fade`. The last song's
    /// frame still under goes, with whatever that song left -- its show,
    /// file watcher, MIDI DMX and tempo -- and what the rig holds lit that
    /// nothing writes. A stage already dark has only the last of those to
    /// lose: what ambient at full left as it was, where it does not light.
    /// A song's show stays.
    fn darken_stage(
        &self,
        rebuilding: &super::timeline::Rebuilding,
        state: &mut AmbientState,
        fade: Duration,
    ) {
        match state.stage {
            Stage::Song => {}
            Stage::Dark => self.fade_out_stale(rebuilding, fade),
            Stage::LastFrame => {
                self.release_song_rebuilding(
                    rebuilding,
                    super::playback::Release::Dark { fade, floor: true },
                );
                state.stage = Stage::Dark;
            }
        }
    }

    /// Fades out over `fade` what the rig holds lit that nothing writes any
    /// more, under a stage already dark otherwise.
    fn fade_out_stale(&self, rebuilding: &super::timeline::Rebuilding, fade: Duration) {
        let floor = self.dark_floor(fade);
        if !floor.is_empty() {
            self.begin_break_fade_over(rebuilding, fade, floor);
        }
    }

    /// What going dark has to fade out besides the engine's own effects:
    /// channels the rig holds lit that the last frame did not write, as it
    /// shows them. A position (pan, tilt) is left out: a fade holds it
    /// rather than taking it dark, so it would only come back as stale
    /// again. What MIDI DMX holds through the store fades in the store
    /// itself, over the same `fade`.
    pub(super) fn dark_floor(&self, fade: Duration) -> Vec<crate::lighting::effects::DmxCommand> {
        // The channels the last frame wrote: one lit but not among them is
        // held by the universe from an effect long gone, which nothing will
        // write again.
        let (written, positions) = {
            let engine = self.effect_engine.lock();
            (engine.wire().written().clone(), engine.position_channels())
        };
        let floor = self
            .universes
            .iter()
            .flat_map(|(&universe, u)| {
                u.lit_channels().into_iter().map(move |(channel, value)| {
                    crate::lighting::effects::DmxCommand {
                        universe,
                        channel,
                        value,
                    }
                })
            })
            .filter(|c| {
                let at = (c.universe, c.channel);
                !positions.contains(&at) && !written.contains(&at)
            })
            .collect();
        self.midi_dmx_store
            .read()
            .fade_out(crate::dmx::universe::dim_ticks(fade));
        floor
    }

    /// Moves the overlay's time on and starts what its timeline fires, its
    /// groups resolved with no overlay lock held, as for the outgoing pass.
    fn advance_overlay(&self, now: Instant) {
        let mut fired = Vec::new();
        {
            let mut overlay = self.ambient_overlay.lock();
            let Some(o) = overlay.as_mut() else {
                return;
            };
            o.advance(now, &mut fired);
        }
        let fired = self.resolve_fired(fired);
        if fired.is_empty() {
            return;
        }
        if let Some(o) = self.ambient_overlay.lock().as_mut() {
            for fired in fired {
                if let Some(engine) = o.engine_of(fired.epoch()) {
                    fired.apply(engine);
                }
            }
        }
    }

    /// Resolves and reads the ambient light for `playlist`, `None` when there
    /// is none or it does not load (logged).
    fn load_ambient(&self, playlist: Option<&PlaylistAmbient>) -> Option<LoadedAmbient> {
        let player = self.lighting_config.as_ref().and_then(|l| l.ambient());
        let settings = match crate::config::ambient::resolve(player, playlist) {
            Ok(settings) => settings?,
            Err(e) => {
                error!(err = %e, "Ambient light is misconfigured; none will play.");
                return None;
            }
        };
        let path = resolve_show_path(self.base_path.as_deref(), &settings.show);
        match self.read_ambient_shows(&path) {
            Ok((content, shows)) => Some(LoadedAmbient {
                settings,
                path,
                content,
                shows,
            }),
            Err(e) => {
                error!(show = %path.display(), err = %e, "Ambient light failed to load; none will play.");
                None
            }
        }
    }

    fn read_ambient_shows(&self, path: &Path) -> Result<(String, Vec<LightShow>), String> {
        let content = crate::util::read_to_string(path).map_err(|e| e.to_string())?;
        let shows =
            crate::lighting::parser::parse_light_file(&self.layers(), &content, Some(path), None)
                .map_err(|e| e.to_string())?;
        if shows.is_empty() {
            return Err("the file has no show".to_string());
        }
        if let Some(ref lighting_config) = self.lighting_config {
            crate::lighting::validation::validate_light_shows(&shows, Some(lighting_config))
                .map_err(|e| e.to_string())?;
        }
        // In the file's order, as a song's shows are.
        Ok((content, shows.into_values().collect()))
    }
}

impl LoadedAmbient {
    /// The same settings and the same shows: nothing to cross into.
    fn same_as(&self, other: &LoadedAmbient) -> bool {
        self.settings == other.settings && self.path == other.path && self.content == other.content
    }
}

/// A show path as written, relative to the project unless absolute.
fn resolve_show_path(base: Option<&Path>, show: &str) -> PathBuf {
    let path = Path::new(show);
    match base {
        Some(base) if path.is_relative() => base.join(path),
        _ => path.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use std::{error::Error, sync::Arc, thread::sleep};

    use super::*;
    use crate::clock::TestClock;
    use crate::config;
    use crate::dmx::ola_client::OlaClientFactory;

    /// A fade of no time is at its end at once, exactly there; one of some
    /// time runs linearly to it and holds.
    #[test]
    fn a_level_fades_linearly_and_holds_at_its_end() {
        let started = Instant::now();
        for from in (0..=100).map(|n| f64::from(n) / 100.0) {
            for to in [0.0, 1.0] {
                let level = Level {
                    from,
                    to,
                    started,
                    over: Duration::ZERO,
                };
                assert_eq!(level.at(started), to, "from {from} to {to} at once");
                assert_eq!(level.at(started + Duration::from_secs(1)), to);
            }
        }
        let level = Level {
            from: 0.2,
            to: 1.0,
            started,
            over: Duration::from_secs(2),
        };
        assert_eq!(level.at(started), 0.2);
        assert!((level.at(started + Duration::from_secs(1)) - 0.6).abs() < 1e-12);
        assert_eq!(level.at(started + Duration::from_secs(2)), 1.0);
        assert_eq!(level.at(started + Duration::from_secs(5)), 1.0);
    }

    /// An engine whose lighting configuration plays `show` (written to a
    /// file in the returned directory) as its ambient light, with the wash
    /// patched at channels 1-3 of universe 5.
    fn ambient_engine(
        show: &str,
        settings: (&str, &str, &str),
    ) -> Result<(tempfile::TempDir, Arc<Engine>), Box<dyn Error>> {
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join("ambient.light"), show)?;
        let (delay, fade_in, fade_out) = settings;
        // The wash is named as a group, so the show validates.
        let groups = std::collections::HashMap::from([(
            "wash".to_string(),
            config::lighting::LogicalGroup::new("wash".to_string(), vec![]),
        )]);
        let lighting = config::Lighting::new(None, Some(groups), None).with_ambient(Some(
            config::ambient::Ambient::new(
                Some(dir.path().join("ambient.light").display().to_string()),
                Some(delay.to_string()),
                Some(fade_in.to_string()),
                Some(fade_out.to_string()),
            ),
        ));
        let engine = Engine::new(
            &config::Dmx::new(
                None,
                None,
                Some(9010),
                vec![config::Universe::new(5, "universe1".to_string())],
                None,
            ),
            Some(&lighting),
            // No project: no lighting system to resolve the wash group
            // against, so it passes through to the fixture.
            None,
            OlaClientFactory::create_mock_client(),
        )?;
        let mut channels = std::collections::HashMap::new();
        for (name, offset) in [("red", 1), ("green", 2), ("blue", 3)] {
            channels.insert(name.to_string(), offset);
        }
        engine
            .effect_engine
            .lock()
            .register_fixture(crate::lighting::effects::FixtureInfo::new(
                "wash".to_string(),
                5,
                1,
                "Generic".to_string(),
                channels.into(),
                None,
            ));
        Ok((dir, Arc::new(engine)))
    }

    fn timeline(source: &str) -> LightingTimeline {
        let shows = crate::lighting::parser::parse_light_shows(source).unwrap();
        LightingTimeline::new(shows.into_values().collect())
    }

    /// Plays `source` as a song's show from the top, as `Engine::play` does.
    fn start_song(engine: &Engine, source: &str) {
        engine.leave_ambient();
        *engine.current_song_timeline.lock() = Some(timeline(source));
        engine.begin_playback_generation();
        engine.update_song_time(Duration::ZERO);
        engine.start_lighting_timeline_at(Duration::ZERO);
    }

    /// One effects-loop tick; the wash's (red, green, blue).
    fn tick(engine: &Engine) -> (f64, f64, f64) {
        engine.effects_loop_tick();
        let universe = engine.get_universe(5).unwrap();
        (
            universe.get_target_value(0),
            universe.get_target_value(1),
            universe.get_target_value(2),
        )
    }

    /// A song frame at song time `secs`.
    fn song_frame(engine: &Engine, secs: f64) -> (f64, f64, f64) {
        engine.update_song_time(Duration::from_secs_f64(secs));
        tick(engine)
    }

    const BLUE: &str =
        "show \"ambient\" {\n    @0.000\n    wash: static, color: \"blue\", duration: 60s\n}\n";
    const RED: &str =
        "show \"song\" {\n    @0.000\n    wash: static, color: \"red\", duration: 60s\n}\n";
    const SPOT_ONLY: &str =
        "show \"song\" {\n    @0.000\n    spot: static, color: \"blue\", duration: 60s\n}\n";
    const GREEN: &str =
        "show \"song\" {\n    @0.000\n    wash: static, color: \"green\", duration: 60s\n}\n";

    #[test]
    fn ambient_fades_in_between_songs_and_out_under_the_next() -> Result<(), Box<dyn Error>> {
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "1s", "400ms"))?;
        start_song(&engine, RED);
        assert_eq!(song_frame(&engine, 1.0), (255.0, 0.0, 0.0));

        // The song ends: ambient fades in from its last frame.
        engine.stop_lighting_timeline();
        engine.idle_ambient(None, true);
        let first = tick(&engine);
        assert!(first.0 > 200.0, "starts from the song's frame: {first:?}");
        sleep(Duration::from_millis(300));
        let mid = tick(&engine);
        assert!(
            mid.0 > 20.0 && mid.2 > 20.0,
            "part way, some of each: {mid:?}"
        );
        sleep(Duration::from_millis(800));
        assert_eq!(tick(&engine), (0.0, 0.0, 255.0));
        assert_eq!(engine.ambient_status().unwrap().state, "playing");

        // The next song: ambient fades out under its show.
        start_song(&engine, GREEN);
        assert!(engine.ambient_status().is_none());
        let first = song_frame(&engine, 0.0);
        assert!(first.2 > 200.0, "starts from ambient: {first:?}");
        sleep(Duration::from_millis(450));
        assert_eq!(song_frame(&engine, 0.45), (0.0, 255.0, 0.0));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn the_profiles_ambient_show_loads_from_outside_the_project() -> Result<(), Box<dyn Error>> {
        // The operator's own ambient show may be outside the project: named
        // by absolute path in a shared directory, or reached through a
        // symlinked one. Only a playlist's needs keeping in, and its writes
        // refuse an absolute path or "..".
        let shared = tempfile::tempdir()?;
        let project = tempfile::tempdir()?;
        std::fs::write(shared.path().join("ambient.light"), BLUE)?;
        std::os::unix::fs::symlink(shared.path(), project.path().join("lighting"))?;
        let groups = std::collections::HashMap::from([(
            "wash".to_string(),
            config::lighting::LogicalGroup::new("wash".to_string(), vec![]),
        )]);
        let absolute = shared.path().join("ambient.light").display().to_string();
        for show in [absolute.as_str(), "lighting/ambient.light"] {
            let lighting = config::Lighting::new(None, Some(groups.clone()), None).with_ambient(
                Some(config::ambient::Ambient::new(
                    Some(show.to_string()),
                    Some("0s".to_string()),
                    Some("0s".to_string()),
                    Some("0s".to_string()),
                )),
            );
            let engine = Engine::new(
                &config::Dmx::new(
                    None,
                    None,
                    Some(9011),
                    vec![config::Universe::new(5, "universe1".to_string())],
                    None,
                ),
                Some(&lighting),
                Some(project.path()),
                OlaClientFactory::create_mock_client(),
            )?;
            assert!(engine.load_ambient(None).is_some(), "{show} was refused");
        }
        Ok(())
    }

    #[test]
    fn the_delay_holds_the_last_frame() -> Result<(), Box<dyn Error>> {
        let (_dir, engine) = ambient_engine(BLUE, ("1s", "0s", "0s"))?;
        start_song(&engine, RED);
        song_frame(&engine, 1.0);
        engine.stop_lighting_timeline();
        engine.idle_ambient(None, true);
        assert_eq!(engine.ambient_status().unwrap().state, "pending");
        assert_eq!(tick(&engine), (255.0, 0.0, 0.0));
        sleep(Duration::from_millis(1100));
        assert_eq!(tick(&engine), (0.0, 0.0, 255.0));
        Ok(())
    }

    #[test]
    fn a_stop_with_no_ambient_goes_dark_and_an_end_holds() -> Result<(), Box<dyn Error>> {
        let none = config::ambient::PlaylistAmbient::Off;
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "0s"))?;
        start_song(&engine, RED);
        song_frame(&engine, 1.0);
        engine.stop_lighting_timeline();
        // A song that ends by itself, with no ambient, holds its look.
        engine.idle_ambient(Some(&none), true);
        assert_eq!(tick(&engine), (255.0, 0.0, 0.0));

        start_song(&engine, RED);
        song_frame(&engine, 1.0);
        engine.stop_lighting_timeline();
        // A stop goes dark over the default fade.
        engine.stop_ambient(Some(&none), true);
        sleep(config::ambient::DEFAULT_AMBIENT_FADE_OUT + Duration::from_millis(200));
        assert_eq!(tick(&engine), (0.0, 0.0, 0.0), "dark, not the stopped song");

        // With ambient light to go to, a stop goes to it.
        start_song(&engine, RED);
        song_frame(&engine, 1.0);
        engine.stop_lighting_timeline();
        engine.stop_ambient(None, false);
        assert_eq!(tick(&engine), (0.0, 0.0, 255.0));
        Ok(())
    }

    #[test]
    fn a_stop_in_on_mode_with_no_ambient_goes_dark() -> Result<(), Box<dyn Error>> {
        let none = config::ambient::PlaylistAmbient::Off;
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "0s"))?;
        engine.set_ambient_mode(AmbientMode::On);
        start_song(&engine, RED);
        song_frame(&engine, 1.0);
        engine.stop_lighting_timeline();
        engine.stop_ambient(Some(&none), true);
        sleep(config::ambient::DEFAULT_AMBIENT_FADE_OUT + Duration::from_millis(200));
        assert_eq!(tick(&engine), (0.0, 0.0, 0.0), "dark, not the stopped song");
        Ok(())
    }

    #[test]
    fn startup_and_a_playlist_switch_skip_the_delay() -> Result<(), Box<dyn Error>> {
        let (_dir, engine) = ambient_engine(BLUE, ("10s", "0s", "0s"))?;
        engine.idle_ambient(None, false);
        assert_eq!(tick(&engine), (0.0, 0.0, 255.0));
        Ok(())
    }

    #[test]
    fn ambient_moves_on_and_starts_again_at_its_end() -> Result<(), Box<dyn Error>> {
        let show = "show \"ambient\" {\n    @0.000\n    wash: static, color: \"blue\", duration: 500ms\n    \
                    @0.500\n    wash: static, color: \"green\", duration: 500ms\n}\n";
        let (_dir, engine) = ambient_engine(show, ("0s", "0s", "0s"))?;
        engine.idle_ambient(None, false);
        assert_eq!(tick(&engine), (0.0, 0.0, 255.0));
        sleep(Duration::from_millis(700));
        assert_eq!(tick(&engine), (0.0, 255.0, 0.0), "its second cue");
        sleep(Duration::from_millis(500));
        assert_eq!(tick(&engine), (0.0, 0.0, 255.0), "round again");
        Ok(())
    }

    #[test]
    fn an_ambient_show_ending_on_a_freeze_holds_it() -> Result<(), Box<dyn Error>> {
        // Blue 0-1 s, then green, frozen at 1.5 s for good. The loop length
        // is the show's end: cut to the last cue, the show would start again
        // at 1.5 s, the freeze never fire and green never be held.
        let show = "show \"ambient\" {\n    @0.000\n    wash: static, color: \"blue\", \
                    duration: 1s, layer: midground, blend_mode: replace\n    \
                    @1.000\n    wash: static, color: \"green\", duration: 5s, \
                    layer: midground, blend_mode: replace\n    \
                    @1.500\n    freeze(layer: midground)\n}\n";
        let (_dir, engine) = ambient_engine(show, ("0s", "0s", "0s"))?;
        engine.idle_ambient(None, false);
        assert_eq!(tick(&engine), (0.0, 0.0, 255.0));
        sleep(Duration::from_millis(1200));
        assert_eq!(tick(&engine), (0.0, 255.0, 0.0), "green at 1.2 s");
        sleep(Duration::from_millis(600));
        assert_eq!(tick(&engine), (0.0, 255.0, 0.0), "green held at 1.8 s");
        Ok(())
    }

    #[test]
    fn no_frame_goes_dark_when_the_show_starts_again() -> Result<(), Box<dyn Error>> {
        let show = "show \"ambient\" {\n    @0.000\n    wash: static, color: \"blue\", duration: 200ms\n}\n";
        let (_dir, engine) = ambient_engine(show, ("0s", "0s", "0s"))?;
        engine.idle_ambient(None, false);
        let until = Instant::now() + Duration::from_millis(700);
        while Instant::now() < until {
            assert_eq!(tick(&engine), (0.0, 0.0, 255.0));
            sleep(Duration::from_millis(5));
        }
        Ok(())
    }

    #[test]
    fn a_playlist_can_change_the_show_or_turn_it_off() -> Result<(), Box<dyn Error>> {
        // A fade out long enough that a slow runner still reads it fading:
        // a 300 ms fade could be past its threshold by the first frame a
        // slow runner reads, 120 ms in.
        let (dir, engine) = ambient_engine(BLUE, ("0s", "0s", "2s"))?;
        std::fs::write(dir.path().join("green.light"), GREEN)?;
        engine.idle_ambient(None, false);
        assert_eq!(tick(&engine), (0.0, 0.0, 255.0));

        // The same again: it plays on rather than restart.
        engine.idle_ambient(None, false);
        assert_eq!(tick(&engine), (0.0, 0.0, 255.0));

        // A playlist with its own show crosses into it.
        let own = config::ambient::PlaylistAmbient::On(config::ambient::Ambient::new(
            Some(dir.path().join("green.light").display().to_string()),
            None,
            None,
            None,
        ));
        engine.idle_ambient(Some(&own), false);
        assert_eq!(tick(&engine), (0.0, 255.0, 0.0));

        // One with none fades it out.
        engine.idle_ambient(Some(&config::ambient::PlaylistAmbient::Off), false);
        assert!(engine.ambient_status().is_none());
        // Fading, not cut: still green.
        let first = tick(&engine);
        assert!(
            first.0 == 0.0 && first.1 > 0.0 && first.2 == 0.0,
            "fades from green: {first:?}"
        );
        sleep(Duration::from_millis(2100));
        assert_eq!(tick(&engine), (0.0, 0.0, 0.0));
        Ok(())
    }

    #[test]
    fn a_show_that_does_not_load_plays_nothing() -> Result<(), Box<dyn Error>> {
        let (_dir, engine) = ambient_engine("show \"ambient\" {", ("0s", "0s", "0s"))?;
        engine.idle_ambient(None, false);
        assert!(engine.ambient_status().is_none());
        assert_eq!(tick(&engine), (0.0, 0.0, 0.0));
        Ok(())
    }

    #[test]
    fn a_song_without_lights_leaves_ambient_playing() -> Result<(), Box<dyn Error>> {
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "0s"))?;
        engine.idle_ambient(None, false);
        assert_eq!(tick(&engine), (0.0, 0.0, 255.0));

        let song_config = config::Song::new(
            "No Light",
            None,
            None,
            None,
            None,
            None,
            vec![],
            std::collections::HashMap::new(),
            Vec::new(),
        );
        let song = Arc::new(crate::songs::Song::new(
            std::path::Path::new("/tmp"),
            &song_config,
        )?);
        let (ready_tx, _ready_rx) = std::sync::mpsc::channel::<()>();
        let clock = crate::clock::PlaybackClock::wall();
        clock.start();
        Engine::play(
            engine.clone(),
            song,
            crate::playsync::PlaybackSync {
                cancel_handle: crate::playsync::CancelHandle::new(),
                ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                clock,
                start_time: Duration::ZERO,
                loop_control: crate::playsync::LoopControl::without_jumps(),
            },
        )?;
        assert_eq!(engine.ambient_status().unwrap().state, "playing");
        assert_eq!(tick(&engine), (0.0, 0.0, 255.0));
        Ok(())
    }

    /// A show the wash plays green from the top, then red fading in over
    /// 2 s from 4 s.
    const GREEN_THEN_RED_FADE: &str = "show \"song\" {\n    @0.000\n    wash: static, color: \"green\", duration: 60s\n    @4.000\n    wash: static red: 100%, up_time: 2s, hold_time: 60s\n}\n";

    /// Runs `hook` in the next show rebuild, between its replay and its
    /// install.
    fn between_replay_and_install(engine: &Engine, hook: impl FnOnce(&Engine) + Send + 'static) {
        *engine.rebuild_hook.lock() = Some(Box::new(hook));
    }

    /// Starts `contender` on a thread of its own while a rebuild is under
    /// way, and checks it waits for that rebuild: the thread, to join once
    /// the rebuild is in.
    fn contend<T: Send + 'static>(
        engine: &Arc<Engine>,
        contender: impl FnOnce(&Engine) -> T + Send + 'static,
    ) -> Arc<parking_lot::Mutex<Option<std::thread::JoinHandle<T>>>> {
        let slot = Arc::new(parking_lot::Mutex::new(None));
        let theirs = slot.clone();
        let engine_for = engine.clone();
        between_replay_and_install(engine, move |_| {
            let thread = std::thread::spawn(move || contender(&engine_for));
            sleep(Duration::from_millis(100));
            assert!(!thread.is_finished(), "it did not wait for the rebuild");
            *theirs.lock() = Some(thread);
        });
        slot
    }

    fn joined<T>(slot: Arc<parking_lot::Mutex<Option<std::thread::JoinHandle<T>>>>) -> T {
        slot.lock()
            .take()
            .expect("the rebuild ran the contender")
            .join()
            .expect("the contender panicked")
    }

    /// Restarts the section at `secs`, as the jump follower does.
    fn restart_at(engine: &Engine, secs: u64) {
        engine.restart_section_rewinding(Duration::from_secs(secs), &|| {
            engine.update_song_time(Duration::from_secs(secs))
        });
    }

    #[test]
    fn a_section_restart_holds_the_frame_until_its_state_is_in() -> Result<(), Box<dyn Error>> {
        // The song time goes back before the section's state goes in, and
        // with the replay off the engine's lock the effects loop would render
        // the old effects at the section's start meanwhile: the red fade,
        // cued after it, at its first frame -- a step down and back.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        start_song(&engine, GREEN_THEN_RED_FADE);
        for secs in [0.5, 4.0, 4.5] {
            song_frame(&engine, secs);
        }
        let before = song_frame(&engine, 5.0);
        assert!(
            before.0 > 50.0 && before.0 < 230.0,
            "red fading in: {before:?}"
        );
        let seen = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let frames = seen.clone();
        between_replay_and_install(&engine, move |engine| {
            for _ in 0..3 {
                frames.lock().push(tick(engine));
            }
        });
        restart_at(&engine, 1);
        assert_eq!(*seen.lock(), vec![before; 3], "the frame did not hold");
        assert!(!engine.rebuild_holding());
        assert_eq!(song_frame(&engine, 1.0), (0.0, 255.0, 0.0));
        Ok(())
    }

    #[test]
    fn a_rebuild_unwinding_lets_the_frame_and_the_lock_go() -> Result<(), Box<dyn Error>> {
        // However a rebuild ends, the rig is not left held, nor the next
        // rebuild waiting.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        start_song(&engine, GREEN_THEN_RED_FADE);
        song_frame(&engine, 5.0);
        between_replay_and_install(&engine, |_| panic!("a rebuild unwinding"));
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            restart_at(&engine, 1);
        }));
        assert!(unwound.is_err());
        assert!(!engine.rebuild_holding(), "the rig held for a rebuild gone");
        assert!(engine.try_rebuilding().is_some(), "the rebuild lock kept");
        restart_at(&engine, 1);
        assert_eq!(song_frame(&engine, 1.0), (0.0, 255.0, 0.0));
        Ok(())
    }

    #[test]
    fn rebuilds_wait_their_turn() -> Result<(), Box<dyn Error>> {
        // Two rebuilds at once -- a reload and a section's restart on the
        // jump follower -- each replace the engine's state whole as they go
        // in: the older going in last would put back the state of its time
        // under a timeline at the newer's. One at a time, the later wins.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        start_song(&engine, GREEN_THEN_RED_FADE);
        song_frame(&engine, 5.0);
        let later = contend(&engine, |engine| restart_at(engine, 6));
        restart_at(&engine, 1);
        joined(later);
        assert!(!engine.rebuild_holding());
        assert_eq!(
            song_frame(&engine, 6.0),
            (255.0, 255.0, 0.0),
            "the later's state"
        );
        Ok(())
    }

    #[test]
    fn the_effects_loop_ticks_on_while_off_waits_on_a_rebuild() -> Result<(), Box<dyn Error>> {
        // Off set during a rebuild's replay waits on the rebuild lock; were
        // it holding the ambient state meanwhile, the effects loop's next
        // tick would wait on that: no frames, fades frozen, MIDI DMX stopped,
        // for the rest of the replay.
        let (_dir, engine) = ambient_engine(BLUE, ("10s", "100ms", "100ms"))?;
        start_song(&engine, GREEN_THEN_RED_FADE);
        song_frame(&engine, 5.0);
        engine.stop_lighting_timeline();
        engine.idle_ambient(None, true);
        let ticked = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = ticked.clone();
        let theirs = engine.clone();
        let off = Arc::new(parking_lot::Mutex::new(None));
        let off_slot = off.clone();
        between_replay_and_install(&engine, move |_| {
            let mode = theirs.clone();
            let off_thread = std::thread::spawn(move || mode.set_ambient_mode(AmbientMode::Off));
            sleep(Duration::from_millis(100));
            let loop_engine = theirs.clone();
            let tick_thread = std::thread::spawn(move || {
                loop_engine.effects_loop_tick();
                seen.store(true, std::sync::atomic::Ordering::SeqCst);
            });
            sleep(Duration::from_millis(300));
            assert!(
                tick_thread.is_finished(),
                "the effects loop waited on the rebuild"
            );
            *off_slot.lock() = Some(off_thread);
        });
        restart_at(&engine, 1);
        off.lock().take().unwrap().join().unwrap();
        assert!(ticked.load(std::sync::atomic::Ordering::SeqCst));
        assert!(engine.gone_dark(), "Off went dark once the rebuild was in");
        Ok(())
    }

    #[test]
    fn a_stale_reload_during_a_restart_leaves_its_cues_firing() -> Result<(), Box<dyn Error>> {
        // A reload from a watcher since let go, coming in during a
        // section's restart, must not overtake it and go no further: the
        // restart's timeline would stay held, and no cue fire for the rest
        // of the song.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        start_song(&engine, GREEN_THEN_RED_FADE);
        song_frame(&engine, 5.0);
        let stale = engine.retire_watcher();
        engine.retire_watcher();
        let reload = contend(&engine, move |engine| {
            engine.reload_show(timeline(RED), None, stale)
        });
        restart_at(&engine, 1);
        assert!(!joined(reload), "the stale reload went in");
        for secs in [1.5, 4.0, 4.5] {
            song_frame(&engine, secs);
        }
        let red = song_frame(&engine, 5.0).0;
        assert!(red > 50.0, "the cue at 4 s did not fire: red {red}");
        assert_eq!(engine.lighting_arming_state().map(|s| s.2), Some(0));
        Ok(())
    }

    #[test]
    fn a_reload_waiting_on_a_restart_goes_in_after_it() -> Result<(), Box<dyn Error>> {
        // A live edit that meets a section's jump waits its turn: coming
        // back false, the watcher would take it for its own end, the edit
        // lost, and hot reload with it for the rest of the song.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        start_song(&engine, GREEN_THEN_RED_FADE);
        song_frame(&engine, 5.0);
        let generation = engine.retire_watcher();
        let reload = contend(&engine, move |engine| {
            engine.reload_show(timeline(RED), None, generation)
        });
        restart_at(&engine, 1);
        assert!(joined(reload), "the edit was dropped");
        assert_eq!(engine.get_timeline_cues().len(), 1, "the edited show");
        assert_eq!(song_frame(&engine, 1.5), (255.0, 0.0, 0.0));
        Ok(())
    }

    #[test]
    fn a_song_let_go_during_a_reload_goes_after_it() -> Result<(), Box<dyn Error>> {
        // A song let go while a reload replays goes once the reload is in,
        // and an edit after reloads nothing: going first, the reload would
        // then put its show and tempo back under the next song.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        let generation = engine.retire_watcher();
        let release = contend(&engine, |engine| {
            engine.release_song(super::super::playback::Release::Replaced)
        });
        assert!(engine.reload_show(timeline(RED), None, generation));
        joined(release);
        assert!(engine.current_song_timeline.lock().is_none());
        assert!(!engine.effect_engine.lock().has_tempo_map());
        assert!(!engine.reload_show(timeline(RED), None, generation));
        assert!(engine.current_song_timeline.lock().is_none());
        Ok(())
    }

    #[test]
    fn a_song_change_lets_the_last_watcher_go_before_its_show_goes_in() -> Result<(), Box<dyn Error>>
    {
        // Let go only after the new song's timeline is in, a reload from the
        // last song's watcher meanwhile would replace the new song's show
        // with the last one's.
        let (dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        let last = dir.path().join("last.light");
        std::fs::write(&last, RED)?;
        let next = dir.path().join("next.light");
        std::fs::write(&next, GREEN_THEN_RED_FADE)?;
        let old = engine.retire_watcher();
        let reload = contend(&engine, move |engine| {
            crate::dmx::watcher::reload_timeline(
                engine,
                &[last],
                None,
                &std::collections::HashMap::new(),
                old,
            )
            .unwrap_or(true)
        });
        let song_config = config::Song::new(
            "Next",
            None,
            None,
            None,
            None,
            Some(vec![config::LightingShow::new(
                next.to_string_lossy().into_owned(),
            )]),
            vec![],
            std::collections::HashMap::new(),
            Vec::new(),
        );
        let song = Arc::new(crate::songs::Song::new(dir.path(), &song_config)?);
        let (ready_tx, _ready_rx) = std::sync::mpsc::channel::<()>();
        let clock = crate::clock::PlaybackClock::wall();
        clock.start();
        let cancel = crate::playsync::CancelHandle::new();
        cancel.cancel();
        Engine::play(
            engine.clone(),
            song,
            crate::playsync::PlaybackSync {
                cancel_handle: cancel,
                ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                clock,
                start_time: Duration::ZERO,
                loop_control: crate::playsync::LoopControl::without_jumps(),
            },
        )?;
        assert!(
            !joined(reload),
            "the last song's watcher reloaded over the next song's start"
        );
        assert_eq!(engine.get_timeline_cues().len(), 2, "the next song's show");
        Ok(())
    }

    #[test]

    fn a_song_without_lights_under_ambient_stops_the_last_songs_watcher()
    -> Result<(), Box<dyn Error>> {
        // A song with no lights of its own, ambient still fading in over
        // the last song's frame, stops that song's show file watcher at
        // once: left running until ambient is all the way in, an edit
        // meanwhile would reload the last song's show under the new song.
        let (dir, engine) = ambient_engine(BLUE, ("0s", "10s", "0s"))?;
        engine.idle_ambient(None, false);
        tick(&engine);
        assert_eq!(engine.ambient_status().unwrap().state, "playing");
        let dsl_path = dir.path().join("last.light");
        std::fs::write(&dsl_path, RED)?;
        let (tx, _rx) = tokio::sync::broadcast::channel(4);
        let generation = engine.retire_watcher();
        *engine.watcher_handle.lock() = Some(crate::dmx::watcher::start_watching(
            Arc::downgrade(&engine),
            generation,
            vec![dsl_path.clone()],
            None,
            Default::default(),
            tx,
        )?);

        let song_config = config::Song::new(
            "No Light",
            None,
            None,
            None,
            None,
            None,
            vec![],
            std::collections::HashMap::new(),
            Vec::new(),
        );
        let song = Arc::new(crate::songs::Song::new(dir.path(), &song_config)?);
        let (ready_tx, _ready_rx) = std::sync::mpsc::channel::<()>();
        let clock = crate::clock::PlaybackClock::wall();
        clock.start();
        Engine::play(
            engine.clone(),
            song,
            crate::playsync::PlaybackSync {
                cancel_handle: crate::playsync::CancelHandle::new(),
                ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                clock,
                start_time: Duration::ZERO,
                loop_control: crate::playsync::LoopControl::without_jumps(),
            },
        )?;
        assert!(
            engine.watcher_handle.lock().is_none(),
            "the last song's watcher outlived it"
        );
        // An edit it took in before it went reloads nothing.
        assert!(!crate::dmx::watcher::reload_timeline(
            &engine,
            &[dsl_path],
            None,
            &std::collections::HashMap::new(),
            generation
        )?);
        assert!(engine.current_song_timeline.lock().is_none());
        assert_eq!(engine.ambient_status().unwrap().state, "playing");
        Ok(())
    }

    /// The wash as the rig shows it to the web UI: (red, green, blue), 0-1.
    fn shown(engine: &Engine) -> (f64, f64, f64) {
        let effect_engine = engine.effect_engine.lock();
        let state = effect_engine.shown_fixture_states().get("wash").cloned();
        let value = |channel: &str| {
            state
                .as_ref()
                .and_then(|s| s.channels.get(channel))
                .map_or(0.0, |c| c.value)
        };
        (value("red"), value("green"), value("blue"))
    }

    /// Red for a second, then green.
    const RED_THEN_GREEN: &str = "show \"song\" {\n    @0.000\n    wash: static, color: \"red\", duration: 1s\n    \
                                  @1.000\n    wash: static, color: \"green\", duration: 60s\n}\n";

    #[test]
    fn on_holds_over_a_song_and_auto_crosses_back_where_it_is() -> Result<(), Box<dyn Error>> {
        let (_dir, engine) = ambient_engine(BLUE, ("5s", "200ms", "200ms"))?;
        // Idle at startup, its delay still to run when the song starts.
        engine.idle_ambient(None, true);
        start_song(&engine, RED_THEN_GREEN);
        assert_eq!(song_frame(&engine, 0.1), (255.0, 0.0, 0.0));

        // On: ambient fades up over the song, with no delay.
        engine.set_ambient_mode(AmbientMode::On);
        let first = song_frame(&engine, 0.1);
        assert!(first.0 > 200.0, "fades from the song: {first:?}");
        sleep(Duration::from_millis(250));
        assert_eq!(song_frame(&engine, 0.35), (0.0, 0.0, 255.0));
        let view = shown(&engine);
        assert!(
            view.2 > 0.99 && view.0 < 0.01,
            "the view shows ambient: {view:?}"
        );
        assert_eq!(engine.ambient_report().state, "playing");

        // The song's show runs on underneath: back to Auto, it crosses to
        // where the song is now, green.
        assert_eq!(song_frame(&engine, 1.5), (0.0, 0.0, 255.0));
        engine.set_ambient_mode(AmbientMode::Auto);
        assert_eq!(engine.ambient_report().state, "off");
        let first = song_frame(&engine, 1.5);
        assert!(first.2 > 200.0, "fades from ambient: {first:?}");
        sleep(Duration::from_millis(250));
        assert_eq!(song_frame(&engine, 1.75), (0.0, 255.0, 0.0));
        let view = shown(&engine);
        assert!(
            view.1 > 0.99 && view.2 < 0.01,
            "the view shows the song: {view:?}"
        );
        Ok(())
    }

    #[test]
    fn on_wins_over_a_song_that_starts() -> Result<(), Box<dyn Error>> {
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "0s"))?;
        engine.set_ambient_mode(AmbientMode::On);
        engine.idle_ambient(None, true);
        assert_eq!(tick(&engine), (0.0, 0.0, 255.0));
        start_song(&engine, RED);
        assert_eq!(engine.ambient_report().state, "playing");
        assert_eq!(song_frame(&engine, 0.5), (0.0, 0.0, 255.0));

        // The song ends with ambient still on; the next idle keeps it.
        engine.stop_lighting_timeline();
        engine.idle_ambient(None, true);
        assert_eq!(tick(&engine), (0.0, 0.0, 255.0));
        Ok(())
    }

    #[test]
    fn off_fades_ambient_out_to_dark_and_keeps_it_off() -> Result<(), Box<dyn Error>> {
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "300ms"))?;
        start_song(&engine, RED);
        song_frame(&engine, 0.5);
        engine.stop_lighting_timeline();
        engine.idle_ambient(None, true);
        assert_eq!(tick(&engine), (0.0, 0.0, 255.0));

        engine.set_ambient_mode(AmbientMode::Off);
        let report = engine.ambient_report();
        assert_eq!((report.mode, report.state), (AmbientMode::Off, "off"));
        let first = tick(&engine);
        assert!(first.2 > 200.0, "fades from ambient: {first:?}");
        sleep(Duration::from_millis(350));
        assert_eq!(tick(&engine), (0.0, 0.0, 0.0), "dark, not the last song");

        // Going idle again plays nothing.
        engine.idle_ambient(None, true);
        assert_eq!(tick(&engine), (0.0, 0.0, 0.0));

        // A song lights as ever.
        start_song(&engine, GREEN);
        assert_eq!(song_frame(&engine, 0.1), (0.0, 255.0, 0.0));

        // Back to Auto between songs: ambient comes up.
        engine.stop_lighting_timeline();
        engine.idle_ambient(None, true);
        engine.set_ambient_mode(AmbientMode::Auto);
        assert_eq!(tick(&engine), (0.0, 0.0, 255.0));
        Ok(())
    }

    /// Patches a spot at channels 4-6 of universe 5, beside the wash.
    fn add_spot(engine: &Engine) {
        let mut channels = std::collections::HashMap::new();
        for (name, offset) in [("red", 1), ("green", 2), ("blue", 3)] {
            channels.insert(name.to_string(), offset);
        }
        engine
            .effect_engine
            .lock()
            .register_fixture(crate::lighting::effects::FixtureInfo::new(
                "spot".to_string(),
                5,
                4,
                "Generic".to_string(),
                channels.into(),
                None,
            ));
    }

    /// The spot's red, which only the vamp lights.
    fn spot_red(engine: &Engine) -> f64 {
        engine.get_universe(5).unwrap().get_target_value(3)
    }

    const VAMP: &str = "show \"song\" {\n    @0.000\n    wash: static, color: \"red\", duration: 60s\n    spot: static, color: \"red\", duration: 60s\n}\n";

    /// A vamp lighting wash and spot breaks out into GREEN, which lights
    /// only the wash, its fade still running at `secs` into GREEN.
    fn vamp_into_green(engine: &Engine) {
        add_spot(engine);
        start_song(engine, VAMP);
        song_frame(engine, 0.5);
        assert_eq!(spot_red(engine), 255.0);
        engine.begin_break_fade(Duration::from_secs(10));
        engine.stop_lighting_timeline();
        start_song(engine, GREEN);
        song_frame(engine, 0.5);
        sleep(Duration::from_millis(200));
        song_frame(engine, 0.7);
        assert!(spot_red(engine) > 200.0, "the vamp still fading");
    }

    #[test]
    fn a_stop_under_a_break_fade_leaves_nothing_lit() -> Result<(), Box<dyn Error>> {
        // A Stop while the vamp still fades under the next song hurries its
        // fade: dropped, the spot, which the next song does not light, would
        // hold.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        engine.set_ambient_mode(AmbientMode::Off);
        // Ambient's settings loaded, as at the player's startup, and its
        // dark fade over.
        engine.idle_ambient(None, false);
        tick(&engine);
        sleep(Duration::from_millis(150));
        tick(&engine);
        vamp_into_green(&engine);
        engine.stop_lighting_timeline();
        engine.cut_break_fade_lights();
        engine.idle_ambient(None, true);
        tick(&engine);
        sleep(Duration::from_millis(300));
        assert_eq!(tick(&engine), (0.0, 0.0, 0.0), "the wash dark");
        assert_eq!(spot_red(&engine), 0.0, "the spot dark too");
        Ok(())
    }

    #[test]
    fn a_seek_under_a_break_fade_lets_the_vamp_go() -> Result<(), Box<dyn Error>> {
        // The same for a seek in the next song: it plays on, the vamp's
        // spot must not hold.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        vamp_into_green(&engine);
        engine.stop_lighting_timeline();
        engine.cut_break_fade_lights();
        start_song(&engine, GREEN);
        song_frame(&engine, 2.0);
        // Ambient's settings unloaded: the default fade_out, a second.
        sleep(Duration::from_millis(1100));
        assert_eq!(
            song_frame(&engine, 3.1),
            (0.0, 255.0, 0.0),
            "the song plays"
        );
        assert_eq!(spot_red(&engine), 0.0, "the vamp gone");
        Ok(())
    }

    #[test]
    fn a_song_ending_under_a_break_fade_lets_that_fade_run_its_length() -> Result<(), Box<dyn Error>>
    {
        // With the mode Off, the song going dark as it ends leaves the
        // vamp's fade under it at its own length, not the same short pace.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        engine.set_ambient_mode(AmbientMode::Off);
        vamp_into_green(&engine);
        // GREEN ends by itself, the vamp still 10 s from out.
        engine.stop_lighting_timeline();
        engine.idle_ambient(None, true);
        tick(&engine);
        sleep(Duration::from_millis(400));
        let (_, green, _) = tick(&engine);
        assert_eq!(green, 0.0, "the song gone dark");
        assert!(spot_red(&engine) > 200.0, "the vamp still at its own pace");
        Ok(())
    }

    #[test]
    fn a_loop_crossfade_under_a_break_fade_keeps_it() -> Result<(), Box<dyn Error>> {
        // The next song looping with a crossfade keeps the vamp's fade under
        // it: dropped, what only the vamp lit would hold.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        vamp_into_green(&engine);
        let before = spot_red(&engine);
        engine.begin_loop_crossfade(
            Some(timeline(GREEN)),
            Duration::from_secs(1),
            Duration::ZERO,
            Duration::from_millis(100),
        );
        song_frame(&engine, 0.05);
        song_frame(&engine, 0.3);
        sleep(Duration::from_millis(300));
        song_frame(&engine, 0.6);
        let after = spot_red(&engine);
        assert!(
            after < before && after > 150.0,
            "fading on: {before} -> {after}"
        );
        assert!(
            engine.get_universe(5).unwrap().get_target_value(1) > 0.0,
            "the song plays"
        );
        Ok(())
    }

    /// Patches a mover with a pan channel at channel 7 of universe 5.
    fn add_mover(engine: &Engine) {
        engine
            .effect_engine
            .lock()
            .register_fixture(crate::lighting::effects::FixtureInfo::new(
                "mover".to_string(),
                5,
                7,
                "Generic".to_string(),
                std::collections::HashMap::from([("pan".to_string(), 1)]).into(),
                None,
            ));
    }

    fn pan(engine: &Engine) -> f64 {
        engine.get_universe(5).unwrap().get_target_value(6)
    }

    /// A show that pans the mover to `value`.
    fn pan_show(value: &str) -> String {
        format!(
            "show \"song\" {{\n    @0.000\n    mover: static, pan: {value}, duration: 60s\n}}\n"
        )
    }

    /// Renders frames 20 ms apart for `secs`, asserting the mover's pan
    /// never steps further than its slowest fade could carry it in 20 ms
    /// (`per_sec`), plus a little. The fades run on `clock`, moved on 20 ms
    /// a frame, not on the wall clock: every frame is at the time it says,
    /// however slow the machine, so a loaded runner cannot make one look
    /// like a jump.
    fn assert_pan_glides(engine: &Engine, clock: &TestClock, secs: f64, per_sec: f64) {
        const FRAME: Duration = Duration::from_millis(20);
        let mut last = pan(engine);
        let mut song = engine.get_song_time().as_secs_f64();
        for _ in 0..(secs / FRAME.as_secs_f64()).ceil() as usize {
            clock.advance(FRAME);
            song += FRAME.as_secs_f64();
            song_frame(engine, song);
            let now = pan(engine);
            let allowed = 6.0 + per_sec * FRAME.as_secs_f64();
            assert!((now - last).abs() <= allowed, "pan stepped {last} to {now}");
            last = now;
        }
    }

    #[test]
    fn a_shorter_fade_ending_first_does_not_jump_a_mover() -> Result<(), Box<dyn Error>> {
        // A mover's pan, held by a newer fade that ends before an older one,
        // does not jump as that newer fade goes.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        let clock = TestClock::start();
        add_mover(&engine);
        // A pans to 80%, then breaks into B (20%) over 2 s; B breaks into
        // GREEN, which does not drive the mover, over 300 ms.
        start_song(&engine, &pan_show("80%"));
        song_frame(&engine, 0.5);
        assert_eq!(pan(&engine), 204.0);
        engine.begin_break_fade(Duration::from_secs(2));
        engine.stop_lighting_timeline();
        start_song(&engine, &pan_show("20%"));
        song_frame(&engine, 0.1);
        clock.advance(Duration::from_millis(200));
        song_frame(&engine, 0.3);
        engine.begin_break_fade(Duration::from_millis(300));
        engine.stop_lighting_timeline();
        start_song(&engine, GREEN);
        // The 300 ms fade moves it fastest: 153 over 0.3 s.
        assert_pan_glides(&engine, &clock, 0.8, 520.0);
        Ok(())
    }

    #[test]
    fn a_loop_pass_going_under_a_fade_does_not_jump_a_mover() -> Result<(), Box<dyn Error>> {
        // A looping song's pass going under an older fade -- its crossfade
        // over, or cut short by another break, the next pass, a stop or a
        // seek -- does not jump the pan it held. Held, it fires no more
        // cues: B's at 5 s would pan the mover to 0.
        let b = "show \"song\" {\n    @0.000\n    mover: static, pan: 20%, duration: 60s\n    @5.000\n    mover: static, pan: 0%, duration: 60s\n}\n";
        for next in ["end", "break", "pass", "stop", "seek"] {
            let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
            let clock = TestClock::start();
            add_mover(&engine);
            start_song(&engine, &pan_show("80%"));
            song_frame(&engine, 0.5);
            engine.begin_break_fade(Duration::from_secs(3));
            engine.stop_lighting_timeline();
            start_song(&engine, b);
            song_frame(&engine, 0.1);
            // A third of the way out, A and B are well apart.
            clock.advance(Duration::from_millis(1000));
            song_frame(&engine, 1.1);
            // B loops into a pass that does not drive the mover, over 500 ms;
            // only the 3 s fade moves the pan meanwhile (153 over 3 s).
            engine.begin_loop_crossfade(
                Some(timeline(GREEN)),
                Duration::from_secs(1),
                Duration::ZERO,
                Duration::from_millis(500),
            );
            assert_pan_glides(&engine, &clock, 0.15, 100.0);
            match next {
                "end" => {}
                "break" => {
                    engine.begin_break_fade(Duration::from_millis(300));
                    engine.stop_lighting_timeline();
                    start_song(&engine, GREEN);
                }
                "pass" => engine.begin_loop_crossfade(
                    Some(timeline(GREEN)),
                    Duration::from_secs(1),
                    Duration::ZERO,
                    Duration::from_millis(500),
                ),
                "stop" => engine.stop_lighting_timeline(),
                _ => {
                    engine.update_song_time(Duration::from_secs(10));
                    engine.start_lighting_timeline_at(Duration::from_secs(10));
                }
            }
            assert_pan_glides(&engine, &clock, 0.8, 100.0);
            // B's 0% cue would leave it near 70; the fade alone, past 100.
            assert!(pan(&engine) > 85.0, "{next}: no cue of B's fired");
        }
        Ok(())
    }

    #[test]
    fn a_loop_pass_going_before_its_first_frame_does_not_jump_a_mover() -> Result<(), Box<dyn Error>>
    {
        // A pass set aside before it has rendered holds the frame its engine
        // shows: an empty one would let the pan it drove fall through to
        // the older fade's.
        for next in ["pass", "stop"] {
            let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
            add_mover(&engine);
            start_song(&engine, &pan_show("80%"));
            song_frame(&engine, 0.5);
            engine.begin_break_fade(Duration::from_secs(3));
            engine.stop_lighting_timeline();
            start_song(&engine, &pan_show("20%"));
            song_frame(&engine, 0.1);
            sleep(Duration::from_millis(1000));
            song_frame(&engine, 1.1);
            let (before, since) = (pan(&engine), Instant::now());
            engine.begin_loop_crossfade(
                Some(timeline(GREEN)),
                Duration::from_secs(1),
                Duration::ZERO,
                Duration::from_millis(500),
            );
            match next {
                "pass" => engine.begin_loop_crossfade(
                    Some(timeline(GREEN)),
                    Duration::from_secs(1),
                    Duration::ZERO,
                    Duration::from_millis(500),
                ),
                _ => engine.stop_lighting_timeline(),
            }
            song_frame(&engine, 0.02);
            let after = pan(&engine);
            // The break fade goes on meanwhile, from 80% to 20% of 255 in its
            // three seconds, however long this thread was kept waiting.
            let faded = since.elapsed().as_secs_f64() * 0.6 * 255.0 / 3.0;
            assert!(
                (after - before).abs() < 10.0 + faded,
                "{next}: {before} -> {after}"
            );
        }
        Ok(())
    }

    #[test]
    fn an_inner_pass_over_inside_a_fade_is_held() -> Result<(), Box<dyn Error>> {
        // A loop break during a crossfade between passes keeps the older
        // pass crossing inside the fade; its crossfade over, it
        // stops rendering and holds its last frame.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        start_song(&engine, RED);
        song_frame(&engine, 0.5);
        engine.begin_loop_crossfade(
            Some(timeline(GREEN)),
            Duration::from_secs(1),
            Duration::ZERO,
            Duration::from_secs(1),
        );
        song_frame(&engine, 0.05);
        engine.begin_break_fade(Duration::from_secs(5));
        engine.stop_lighting_timeline();
        start_song(&engine, BLUE);
        let inner_held = |engine: &Engine| {
            engine.break_fades.lock()[0]
                .inner()
                .map(|inner| inner.is_held())
        };
        song_frame(&engine, 0.01);
        assert_eq!(inner_held(&engine), Some(false), "still crossing");
        sleep(Duration::from_millis(1200));
        song_frame(&engine, 1.2);
        assert_eq!(inner_held(&engine), Some(true), "over, and held");
        Ok(())
    }

    #[test]
    fn a_merged_held_pass_shows_what_it_sends() -> Result<(), Box<dyn Error>> {
        // Two held passes merged into one show the newer one's pan, as the
        // rig gets it.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        add_mover(&engine);
        start_song(&engine, &pan_show("80%"));
        song_frame(&engine, 0.5);
        engine.begin_break_fade(Duration::from_secs(2));
        engine.stop_lighting_timeline();
        start_song(&engine, &pan_show("20%"));
        song_frame(&engine, 0.1);
        // B's pass (20%) goes into one at 50%, which goes into GREEN.
        for next in [pan_show("50%"), GREEN.to_string()] {
            engine.begin_loop_crossfade(
                Some(timeline(&next)),
                Duration::from_secs(1),
                Duration::ZERO,
                Duration::from_millis(50),
            );
            song_frame(&engine, 0.01);
            song_frame(&engine, 0.2);
        }
        assert_eq!(engine.break_fades.lock().len(), 2);
        // Half way out, the held pan (50%) shows through A's (80%).
        sleep(Duration::from_millis(800));
        song_frame(&engine, 1.0);
        let sent = pan(&engine);
        assert!(sent < 190.0, "the held pass shows through: {sent}");
        let shown =
            engine.effect_engine.lock().shown_fixture_states()["mover"].channels["pan"].value;
        assert!(
            (shown * 255.0 - sent).abs() < 3.0,
            "shows {} but sends {sent}",
            shown * 255.0
        );
        Ok(())
    }

    #[test]
    fn a_pass_crossfade_ending_shows_what_it_sends() -> Result<(), Box<dyn Error>> {
        // The frame a loop pass's crossfade ends in sends the blend -- a
        // mover only the outgoing pass drove holding its pan -- and shows
        // it, as every other layer's blend shows what it sends, not the
        // incoming pass alone without the mover.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        add_mover(&engine);
        start_song(&engine, &pan_show("80%"));
        song_frame(&engine, 0.5);
        engine.begin_loop_crossfade(
            Some(timeline(GREEN)),
            Duration::from_secs(1),
            Duration::ZERO,
            Duration::from_millis(50),
        );
        // Past the overlap: the crossfade ends in this frame.
        song_frame(&engine, 0.2);
        assert!(engine.outgoing_pass.lock().is_none());
        let sent = pan(&engine);
        assert_eq!(sent, 204.0, "the pan held");
        let shown = engine
            .effect_engine
            .lock()
            .shown_fixture_states()
            .get("mover")
            .and_then(|state| state.channels.get("pan"))
            .map(|pan| pan.value * 255.0);
        assert!(
            shown.is_some_and(|shown| (shown - sent).abs() < 3.0),
            "shows {shown:?} but sends {sent}"
        );
        Ok(())
    }

    #[test]
    fn a_fade_over_under_an_older_one_fires_no_more_cues() -> Result<(), Box<dyn Error>> {
        // A fade that is over, kept for an older one still going out, plays
        // its song's show no further: B's cue at 1 s would move the mover
        // under A's fade long after B had faded out.
        let b = "show \"song\" {\n    @0.000\n    mover: static, pan: 20%, duration: 60s\n    @1.000\n    mover: static, pan: 0%, duration: 60s\n}\n";
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        let clock = TestClock::start();
        add_mover(&engine);
        start_song(&engine, &pan_show("80%"));
        song_frame(&engine, 0.5);
        engine.begin_break_fade(Duration::from_secs(6));
        engine.stop_lighting_timeline();
        start_song(&engine, b);
        song_frame(&engine, 0.1);
        engine.begin_break_fade(Duration::from_millis(300));
        engine.stop_lighting_timeline();
        start_song(&engine, GREEN);
        // Past B's fade and its cue: only A's 6 s fade moves the pan.
        assert_pan_glides(&engine, &clock, 1.5, 100.0);
        let fades = engine.break_fades.lock();
        assert_eq!(fades.len(), 2);
        assert!(fades[1].is_held(), "B's fade, over, is held");
        Ok(())
    }

    #[test]
    fn a_fade_ending_in_the_frame_its_cue_is_due_fires_it_not() -> Result<(), Box<dyn Error>> {
        // A frame late enough to find B's fade over and its cue at 1 s due
        // holds the fade before it looks at the cue: firing the cue first
        // would move what the fade held, a step in the pan.
        let b = "show \"song\" {\n    @0.000\n    mover: static, pan: 20%, duration: 60s\n    @1.000\n    mover: static, pan: 0%, duration: 60s\n}\n";
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        add_mover(&engine);
        start_song(&engine, &pan_show("80%"));
        song_frame(&engine, 0.5);
        engine.begin_break_fade(Duration::from_secs(6));
        engine.stop_lighting_timeline();
        start_song(&engine, b);
        song_frame(&engine, 0.1);
        engine.begin_break_fade(Duration::from_millis(300));
        engine.stop_lighting_timeline();
        start_song(&engine, GREEN);
        // No frame until both B's fade is over and its cue is due.
        sleep(Duration::from_millis(1100));
        song_frame(&engine, 1.2);
        let fades = engine.break_fades.lock();
        assert_eq!(fades.len(), 2);
        assert!(fades[1].is_held(), "B's fade, over, is held");
        let pan = fades[1]
            .last
            .iter()
            .find(|c| c.channel == 7)
            .map(|c| c.value);
        assert_eq!(pan, Some(51), "held at 20%, its 0% cue not fired");
        Ok(())
    }

    #[test]
    fn a_song_looping_under_a_long_fade_adds_one_held_layer() -> Result<(), Box<dyn Error>> {
        // Passes going under the fade merge into one held layer: one each
        // would render a whole engine each frame until the fade was out.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        add_mover(&engine);
        start_song(&engine, &pan_show("80%"));
        song_frame(&engine, 0.5);
        engine.begin_break_fade(Duration::from_secs(30));
        engine.stop_lighting_timeline();
        start_song(&engine, &pan_show("20%"));
        song_frame(&engine, 0.1);
        for _ in 0..10 {
            engine.begin_loop_crossfade(
                Some(timeline(GREEN)),
                Duration::from_secs(1),
                Duration::ZERO,
                Duration::from_millis(50),
            );
            song_frame(&engine, 0.01);
            song_frame(&engine, 0.2);
        }
        let fades = engine.break_fades.lock();
        assert_eq!(fades.len(), 2, "the fade, and one held pass");
        assert!(fades[1].is_held());
        Ok(())
    }

    #[test]
    fn a_show_over_before_its_song_still_goes_dark_while_off() -> Result<(), Box<dyn Error>> {
        // A show whose effects have all ended goes dark too: nothing writes
        // a channel no effect drives, and the engine darkened has nothing
        // left to fade, so the last frame would stay on the rig.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        engine.set_ambient_mode(AmbientMode::Off);
        engine.idle_ambient(None, false);
        tick(&engine);
        sleep(Duration::from_millis(150));
        tick(&engine);
        start_song(
            &engine,
            "show \"song\" {\n    @0.000\n    wash: static, color: \"red\", duration: 200ms\n}\n",
        );
        assert_eq!(song_frame(&engine, 0.1), (255.0, 0.0, 0.0));
        // The effect is over: its channels go as it does.
        assert_eq!(song_frame(&engine, 0.5), (0.0, 0.0, 0.0));
        // Something no frame writes -- written straight to the universe, as
        // MIDI DMX on an unpatched channel is -- the rig holds lit.
        engine
            .get_universe(5)
            .unwrap()
            .update_effect_commands(vec![(1, 255)]);
        assert_eq!(tick(&engine), (255.0, 0.0, 0.0));
        // The song ends.
        engine.stop_lighting_timeline();
        engine.idle_ambient(None, true);
        tick(&engine);
        sleep(Duration::from_millis(300));
        assert_eq!(tick(&engine), (0.0, 0.0, 0.0), "dark over fade_out");
        Ok(())
    }

    #[test]
    fn what_ambient_left_unlit_goes_dark_when_it_leaves() -> Result<(), Box<dyn Error>> {
        // Ambient at full leaves what it does not light as it was; when it
        // then goes (the mode set Off), that goes dark rather than staying
        // lit for good.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "100ms", "100ms"))?;
        add_spot(&engine);
        start_song(&engine, GREEN);
        song_frame(&engine, 0.1);
        // The spot lit by what no frame writes: MIDI DMX on an unpatched
        // channel, straight to the universe.
        engine
            .get_universe(5)
            .unwrap()
            .update_effect_commands(vec![(4, 255)]);
        song_frame(&engine, 0.5);
        assert_eq!(spot_red(&engine), 255.0, "held, nothing writing it");
        engine.stop_lighting_timeline();
        engine.idle_ambient(None, true);
        for _ in 0..3 {
            tick(&engine);
            sleep(Duration::from_millis(100));
        }
        tick(&engine);
        assert_eq!(engine.ambient_report().state, "playing");
        assert_eq!(spot_red(&engine), 255.0, "left as it was under ambient");
        engine.set_ambient_mode(AmbientMode::Off);
        tick(&engine);
        sleep(Duration::from_millis(300));
        tick(&engine);
        assert_eq!(spot_red(&engine), 0.0, "dark once ambient has gone");
        Ok(())
    }

    #[test]
    fn a_held_position_does_not_stack_dark_fades() -> Result<(), Box<dyn Error>> {
        // A mover's pan the rig holds with nothing writing it is not stale:
        // no fade takes a position dark, so each idle would push a fade that
        // crossed the next song in from black.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        engine.set_ambient_mode(AmbientMode::Off);
        add_mover(&engine);
        engine.idle_ambient(None, false);
        tick(&engine);
        sleep(Duration::from_millis(150));
        tick(&engine);
        assert!(engine.break_fades.lock().is_empty());
        // The pan held, nothing writing it.
        engine
            .get_universe(5)
            .unwrap()
            .update_effect_commands(vec![(7, 127)]);
        tick(&engine);
        assert_eq!(pan(&engine), 127.0);
        // Idle again, as a Stop while stopped is.
        engine.idle_ambient(None, true);
        assert!(engine.break_fades.lock().is_empty(), "nothing to fade");
        start_song(&engine, RED);
        assert_eq!(
            song_frame(&engine, 0.1),
            (255.0, 0.0, 0.0),
            "no fade in from black"
        );
        Ok(())
    }

    #[test]
    fn midi_dmx_through_the_store_goes_dark_while_off() -> Result<(), Box<dyn Error>> {
        // A patched channel MIDI DMX held is not written from the store
        // after the stage goes dark.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        engine.set_ambient_mode(AmbientMode::Off);
        {
            let mut store = engine.midi_dmx_store.write();
            store.register_slot(5, 1, "wash", "red");
            store.register_universe(5);
        }
        {
            let mut main = engine.effect_engine.lock();
            main.set_midi_dmx_store(engine.midi_dmx_store.clone());
            let mut channels = std::collections::HashMap::new();
            for (name, offset) in [("red", 1), ("green", 2), ("blue", 3)] {
                channels.insert(name.to_string(), offset);
            }
            main.register_fixture(crate::lighting::effects::FixtureInfo::new(
                "wash".to_string(),
                5,
                1,
                "Generic".to_string(),
                channels.into(),
                None,
            ));
        }
        // A song lighting only the spot: the wash is MIDI DMX's alone.
        add_spot(&engine);
        start_song(
            &engine,
            "show \"song\" {\n    @0.000\n    spot: static, color: \"blue\", duration: 60s\n}\n",
        );
        // NoteOn key 0 is DMX channel 1, the wash's red; velocity 127, 254.
        engine.handle_midi_event_by_id(
            5,
            midly::MidiMessage::NoteOn {
                key: 0.into(),
                vel: 127.into(),
            },
        );
        engine.midi_dmx_store.read().tick();
        assert_eq!(song_frame(&engine, 0.1).0, 254.0);
        engine.stop_lighting_timeline();
        engine.idle_ambient(None, true);
        // The store fades frame by frame: 100 ms is under five.
        for _ in 0..8 {
            tick(&engine);
            sleep(Duration::from_millis(25));
        }
        assert_eq!(tick(&engine), (0.0, 0.0, 0.0), "dark over fade_out");
        Ok(())
    }

    #[test]
    fn off_during_ambients_delay_goes_dark() -> Result<(), Box<dyn Error>> {
        // Off set while ambient still waits out its delay takes the last
        // song's frame down, though there is no ambient yet to take down.
        let (_dir, engine) = ambient_engine(BLUE, ("10s", "100ms", "100ms"))?;
        start_song(&engine, RED);
        song_frame(&engine, 0.5);
        engine.stop_lighting_timeline();
        engine.idle_ambient(None, true);
        tick(&engine);
        assert_eq!(engine.ambient_report().state, "pending");
        engine.set_ambient_mode(AmbientMode::Off);
        tick(&engine);
        sleep(Duration::from_millis(300));
        assert_eq!(tick(&engine), (0.0, 0.0, 0.0));
        Ok(())
    }

    #[test]
    fn a_patched_channel_under_an_older_fade_is_not_floored() -> Result<(), Box<dyn Error>> {
        // Every patched channel has a MIDI DMX store slot, MIDI or not;
        // going dark flooring them all at their value would bring one an
        // older fade is still taking out back up under it.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        engine.set_ambient_mode(AmbientMode::Off);
        {
            let mut store = engine.midi_dmx_store.write();
            for (channel, name) in [(4, "red"), (5, "green"), (6, "blue")] {
                store.register_slot(5, channel, "spot", name);
            }
            store.register_universe(5);
        }
        engine
            .effect_engine
            .lock()
            .set_midi_dmx_store(engine.midi_dmx_store.clone());
        add_spot(&engine);
        start_song(&engine, VAMP);
        song_frame(&engine, 0.5);
        engine.begin_break_fade(Duration::from_secs(2));
        engine.stop_lighting_timeline();
        start_song(&engine, GREEN);
        song_frame(&engine, 0.1);
        sleep(Duration::from_millis(1000));
        song_frame(&engine, 1.1);
        let before = spot_red(&engine);
        // GREEN ends, the vamp's spot half way out. Through the dark fade
        // (100 ms), the spot only goes on down.
        engine.stop_lighting_timeline();
        engine.idle_ambient(None, true);
        let mut last = before;
        for _ in 0..6 {
            tick(&engine);
            let now = spot_red(&engine);
            assert!(now <= last, "the spot went on down: {last} -> {now}");
            last = now;
            sleep(Duration::from_millis(25));
        }
        Ok(())
    }

    #[test]
    fn a_midi_held_channel_under_an_older_fade_does_not_jump() -> Result<(), Box<dyn Error>> {
        // A channel MIDI DMX drove, under an older fade still taking it
        // out, is not floored at what the rig shows -- the fade's blend
        // already -- for that fade to cross over again: it would jump up.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        engine.set_ambient_mode(AmbientMode::Off);
        {
            let mut store = engine.midi_dmx_store.write();
            for (channel, name) in [(4, "red"), (5, "green"), (6, "blue")] {
                store.register_slot(5, channel, "spot", name);
            }
            store.register_universe(5);
        }
        engine
            .effect_engine
            .lock()
            .set_midi_dmx_store(engine.midi_dmx_store.clone());
        add_spot(&engine);
        start_song(&engine, VAMP);
        song_frame(&engine, 0.5);
        engine.begin_break_fade(Duration::from_secs(2));
        engine.stop_lighting_timeline();
        start_song(&engine, GREEN);
        song_frame(&engine, 0.1);
        sleep(Duration::from_millis(1000));
        // MIDI DMX sets the spot's red to 20 (NoteOn key 3 is channel 4).
        engine.handle_midi_event_by_id(
            5,
            midly::MidiMessage::NoteOn {
                key: 3.into(),
                vel: 10.into(),
            },
        );
        engine.midi_dmx_store.read().tick();
        song_frame(&engine, 1.1);
        let before = spot_red(&engine);
        // GREEN ends: through the dark fade the spot only goes on down.
        engine.stop_lighting_timeline();
        engine.idle_ambient(None, true);
        let mut last = before;
        for _ in 0..6 {
            tick(&engine);
            let now = spot_red(&engine);
            assert!(now <= last + 1.0, "the spot went on down: {last} -> {now}");
            last = now;
            sleep(Duration::from_millis(25));
        }
        Ok(())
    }

    /// MIDI DMX on the wash's red through the store, held at 200.
    fn midi_red_200(engine: &Engine) {
        {
            let mut store = engine.midi_dmx_store.write();
            for (channel, name) in [(1, "red"), (2, "green"), (3, "blue")] {
                store.register_slot(5, channel, "wash", name);
            }
            store.register_universe(5);
        }
        let mut main = engine.effect_engine.lock();
        main.set_midi_dmx_store(engine.midi_dmx_store.clone());
        let mut channels = std::collections::HashMap::new();
        for (name, offset) in [("red", 1), ("green", 2), ("blue", 3)] {
            channels.insert(name.to_string(), offset);
        }
        main.register_fixture(crate::lighting::effects::FixtureInfo::new(
            "wash".to_string(),
            5,
            1,
            "Generic".to_string(),
            channels.into(),
            None,
        ));
    }

    fn send_red_200(engine: &Engine) {
        engine.handle_midi_event_by_id(
            5,
            midly::MidiMessage::NoteOn {
                key: 0.into(),
                vel: 100.into(),
            },
        );
        engine.midi_dmx_store.read().tick();
    }

    fn wash_red(engine: &Engine) -> f64 {
        engine.get_universe(5).unwrap().get_target_value(0)
    }

    /// Renders frames 20 ms apart for `frames`, asserting the wash's red
    /// only goes down, by no more than a 500 ms fade would in a frame.
    fn assert_red_fades(engine: &Engine, frames: usize) {
        let mut last = wash_red(engine);
        for _ in 0..frames {
            sleep(Duration::from_millis(20));
            tick(engine);
            let now = wash_red(engine);
            assert!(
                now <= last + 1.0 && last - now < 30.0,
                "red {last} -> {now}"
            );
            last = now;
        }
    }

    #[test]
    fn midi_dmx_under_ambient_fades_as_ambient_goes() -> Result<(), Box<dyn Error>> {
        // Ambient's engine renders the store too: clearing it would cut the
        // MIDI DMX ambient is showing -- the spot's, which ambient does not
        // light -- to black at once.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "50ms", "500ms"))?;
        add_spot(&engine);
        {
            let mut store = engine.midi_dmx_store.write();
            for (channel, name) in [(4, "red"), (5, "green"), (6, "blue")] {
                store.register_slot(5, channel, "spot", name);
            }
            store.register_universe(5);
        }
        engine
            .effect_engine
            .lock()
            .set_midi_dmx_store(engine.midi_dmx_store.clone());
        engine.idle_ambient(None, false);
        // NoteOn key 3 is channel 4, the spot's red; velocity 100, 200.
        engine.handle_midi_event_by_id(
            5,
            midly::MidiMessage::NoteOn {
                key: 3.into(),
                vel: 100.into(),
            },
        );
        for _ in 0..6 {
            tick(&engine);
            sleep(Duration::from_millis(20));
        }
        assert_eq!(engine.ambient_report().state, "playing");
        assert_eq!(spot_red(&engine), 200.0);
        engine.set_ambient_mode(AmbientMode::Off);
        let mut last = spot_red(&engine);
        for _ in 0..40 {
            sleep(Duration::from_millis(20));
            tick(&engine);
            let now = spot_red(&engine);
            assert!(
                now <= last + 1.0 && last - now < 30.0,
                "red {last} -> {now}"
            );
            last = now;
        }
        assert_eq!(spot_red(&engine), 0.0);
        Ok(())
    }

    #[test]
    fn midi_dmx_under_an_older_fade_fades_without_a_step() -> Result<(), Box<dyn Error>> {
        // An older fade's engine renders the store too: clearing it would
        // take that side of its crossfade away at once, and step the channel.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "500ms"))?;
        engine.set_ambient_mode(AmbientMode::Off);
        add_spot(&engine);
        midi_red_200(&engine);
        start_song(&engine, SPOT_ONLY);
        send_red_200(&engine);
        song_frame(&engine, 0.5);
        engine.begin_break_fade(Duration::from_secs(2));
        engine.stop_lighting_timeline();
        start_song(&engine, SPOT_ONLY);
        send_red_200(&engine);
        song_frame(&engine, 0.1);
        sleep(Duration::from_millis(500));
        song_frame(&engine, 0.6);
        assert_eq!(wash_red(&engine), 200.0);
        engine.stop_lighting_timeline();
        engine.idle_ambient(None, true);
        assert_red_fades(&engine, 40);
        assert_eq!(wash_red(&engine), 0.0);
        Ok(())
    }

    #[test]
    fn midi_dmx_goes_dark_when_the_stage_darkens_before_a_frame() -> Result<(), Box<dyn Error>> {
        // Gone dark before the engine swapped in has rendered, the channel
        // MIDI DMX held goes dark too rather than staying lit.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        engine.set_ambient_mode(AmbientMode::Off);
        add_spot(&engine);
        midi_red_200(&engine);
        start_song(&engine, SPOT_ONLY);
        send_red_200(&engine);
        song_frame(&engine, 0.5);
        assert_eq!(wash_red(&engine), 200.0);
        engine.begin_break_fade(Duration::from_millis(100));
        engine.stop_lighting_timeline();
        engine.idle_ambient(None, true);
        for _ in 0..30 {
            tick(&engine);
            sleep(Duration::from_millis(20));
        }
        assert_eq!(wash_red(&engine), 0.0);
        Ok(())
    }

    #[test]
    fn midi_dmx_fading_out_finishes_under_the_next_song() -> Result<(), Box<dyn Error>> {
        // The next song's start clears the store: a slot still fading out
        // goes inactive, and with nothing writing it again the rig would
        // hold it.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "1s"))?;
        engine.set_ambient_mode(AmbientMode::Off);
        add_spot(&engine);
        midi_red_200(&engine);
        start_song(&engine, SPOT_ONLY);
        send_red_200(&engine);
        song_frame(&engine, 0.5);
        engine.stop_lighting_timeline();
        engine.idle_ambient(None, true);
        for _ in 0..20 {
            tick(&engine);
        }
        let mid = wash_red(&engine);
        assert!(mid > 0.0 && mid < 200.0, "part way: {mid}");
        start_song(&engine, SPOT_ONLY);
        for i in 0..60 {
            song_frame(&engine, 0.02 * f64::from(i));
        }
        assert_eq!(wash_red(&engine), 0.0, "on down to dark");
        Ok(())
    }

    #[test]
    fn ambient_starting_over_leaves_midi_dmx_be() -> Result<(), Box<dyn Error>> {
        // Ambient's show starting over at its loop leaves the store every
        // engine shares: cleared, MIDI DMX would go, and a fade of it under
        // way stick.
        let short = "show \"ambient\" {\n    @0.000\n    wash: static, color: \"blue\", duration: 250ms\n    @0.250\n    wash: static, color: \"blue\", duration: 250ms\n}\n";
        let (_dir, engine) = ambient_engine(short, ("0s", "50ms", "1s"))?;
        add_spot(&engine);
        {
            let mut store = engine.midi_dmx_store.write();
            for (channel, name) in [(4, "red"), (5, "green"), (6, "blue")] {
                store.register_slot(5, channel, "spot", name);
            }
            store.register_universe(5);
        }
        engine
            .effect_engine
            .lock()
            .set_midi_dmx_store(engine.midi_dmx_store.clone());
        engine.idle_ambient(None, false);
        engine.handle_midi_event_by_id(
            5,
            midly::MidiMessage::NoteOn {
                key: 3.into(),
                vel: 100.into(),
            },
        );
        // Through more than one of ambient's loops, MIDI DMX holds.
        for _ in 0..40 {
            tick(&engine);
            sleep(Duration::from_millis(20));
        }
        assert_eq!(engine.ambient_report().state, "playing");
        assert_eq!(spot_red(&engine), 200.0, "held through ambient's loops");
        assert_eq!(
            engine.midi_dmx_store.read().iter_active().count(),
            1,
            "still MIDI's, not left behind"
        );
        // Off: it fades out over a second, through more of them.
        engine.set_ambient_mode(AmbientMode::Off);
        for _ in 0..80 {
            tick(&engine);
            sleep(Duration::from_millis(20));
        }
        assert_eq!(spot_red(&engine), 0.0);
        Ok(())
    }

    #[test]
    fn going_idle_again_does_not_slow_a_midi_dmx_fade() -> Result<(), Box<dyn Error>> {
        // An idle does not restart the store's fade from where it is, over
        // the whole fade again: pressed often, it would crawl.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "1s"))?;
        engine.set_ambient_mode(AmbientMode::Off);
        add_spot(&engine);
        midi_red_200(&engine);
        start_song(&engine, SPOT_ONLY);
        send_red_200(&engine);
        song_frame(&engine, 0.5);
        engine.stop_lighting_timeline();
        engine.idle_ambient(None, true);
        // A second is 44 frames; idle again every 10.
        let mut frames = 0;
        while wash_red(&engine) > 0.0 && frames < 200 {
            if frames % 10 == 9 {
                engine.idle_ambient(None, true);
            }
            tick(&engine);
            frames += 1;
        }
        assert!(frames <= 50, "dark in {frames} frames");
        Ok(())
    }

    #[test]
    fn off_over_a_dark_stage_takes_what_is_lit_since_out() -> Result<(), Box<dyn Error>> {
        // Off set over a stage already dark, with no ambient up, takes out
        // what the rig holds lit that nothing writes, as going idle while
        // Off -- and ambient leaving -- does. Off is dark between songs
        // either way.
        let (_dir, engine) = ambient_engine(BLUE, ("10s", "100ms", "100ms"))?;
        engine.idle_ambient(None, true);
        engine.set_ambient_mode(AmbientMode::Off);
        tick(&engine);
        assert!(engine.gone_dark());
        // Lit by what no frame writes, straight to the universe.
        engine
            .get_universe(5)
            .unwrap()
            .update_effect_commands(vec![(1, 255)]);
        assert_eq!(tick(&engine), (255.0, 0.0, 0.0));
        engine.set_ambient_mode(AmbientMode::Off);
        tick(&engine);
        sleep(Duration::from_millis(300));
        tick(&engine);
        assert_eq!(tick(&engine), (0.0, 0.0, 0.0));
        Ok(())
    }

    #[test]
    fn off_after_ambient_with_no_show_goes_dark() -> Result<(), Box<dyn Error>> {
        // Auto with no show for the playlist holds the last song's frame;
        // Off set after takes it dark.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "100ms", "100ms"))?;
        start_song(&engine, RED);
        song_frame(&engine, 0.5);
        engine.stop_lighting_timeline();
        engine.idle_ambient(Some(&crate::config::ambient::PlaylistAmbient::Off), true);
        tick(&engine);
        assert_eq!(tick(&engine), (255.0, 0.0, 0.0), "held, no ambient");
        engine.set_ambient_mode(AmbientMode::Off);
        tick(&engine);
        sleep(Duration::from_millis(1200));
        assert_eq!(tick(&engine), (0.0, 0.0, 0.0));
        Ok(())
    }

    #[test]
    fn an_effect_ending_mid_song_lets_its_channels_go() -> Result<(), Box<dyn Error>> {
        // An effect that ends mid-song takes its last value off the rig, as
        // the view shows it: nothing writes the channel again otherwise.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        add_spot(&engine);
        start_song(
            &engine,
            "show \"song\" {\n    @0.000\n    wash: static, color: \"blue\", duration: 10s\n    spot: static, color: \"green\", duration: 300ms\n}\n",
        );
        song_frame(&engine, 0.1);
        let green = |engine: &Engine| engine.get_universe(5).unwrap().get_target_value(4);
        assert_eq!(green(&engine), 255.0);
        song_frame(&engine, 0.5);
        song_frame(&engine, 0.6);
        assert_eq!(green(&engine), 0.0, "the spot's effect is over");
        assert_eq!(
            song_frame(&engine, 0.7),
            (0.0, 0.0, 255.0),
            "the wash plays on"
        );
        Ok(())
    }

    #[test]
    fn a_ganged_bar_lets_every_section_go() -> Result<(), Box<dyn Error>> {
        // A bar's sections ganged to its first, and a 16-bit dimmer's fine
        // byte, are let go as their effect ends, not only the coarse byte
        // of the first section.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        let mut defs = std::collections::HashMap::new();
        let mut red = crate::lighting::types::ChannelDef::at(1);
        red.mirrors = vec![(4, None)];
        defs.insert("red".to_string(), red);
        let mut dimmer = crate::lighting::types::ChannelDef::at(2);
        dimmer.fine = Some(3);
        defs.insert("dimmer".to_string(), dimmer);
        engine.effect_engine.lock().register_fixture(
            crate::lighting::effects::FixtureInfo::new(
                "bar".to_string(),
                5,
                10,
                "Generic".to_string(),
                std::collections::HashMap::from([
                    ("red".to_string(), 1),
                    ("dimmer".to_string(), 2),
                    ("green".to_string(), 5),
                    ("blue".to_string(), 6),
                ])
                .into(),
                None,
            )
            .with_channel_defs(defs.into()),
        );
        start_song(
            &engine,
            "show \"song\" {\n    @0.000\n    bar: static, color: \"red\", dimmer: 100%, duration: 300ms\n}\n",
        );
        song_frame(&engine, 0.1);
        let at = |engine: &Engine, ch: usize| engine.get_universe(5).unwrap().get_target_value(ch);
        // Channels 10-13: red, dimmer, dimmer fine, red's mirror.
        assert!(at(&engine, 9) > 0.0 && at(&engine, 12) > 0.0, "lit");
        song_frame(&engine, 0.5);
        song_frame(&engine, 0.6);
        for ch in 9..13 {
            assert_eq!(at(&engine, ch), 0.0, "channel {} let go", ch + 1);
        }
        Ok(())
    }

    #[test]
    fn a_cue_at_the_start_point_is_not_lost_to_the_start() -> Result<(), Box<dyn Error>> {
        // The effects loop firing the cue at the start point between the
        // timeline's arming and the old effects' clearing would see the
        // clearing take it: the look gone until the next cue.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let looper = {
            let (engine, stop) = (engine.clone(), stop.clone());
            std::thread::spawn(move || {
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    let _ = engine.update_song_lighting(Duration::ZERO);
                }
            })
        };
        let mut lost = 0;
        for _ in 0..2000 {
            *engine.current_song_timeline.lock() = Some(timeline(RED));
            engine.update_song_time(Duration::ZERO);
            engine.start_lighting_timeline_at(Duration::ZERO);
            let _ = engine.update_song_lighting(Duration::ZERO);
            // An update the loop took but has yet to apply lands shortly.
            let started = std::time::Instant::now();
            while engine.effect_engine.lock().active_effects_count() == 0
                && started.elapsed() < Duration::from_millis(50)
            {
                std::thread::yield_now();
            }
            if engine.effect_engine.lock().active_effects_count() == 0 {
                lost += 1;
            }
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        looper.join().unwrap();
        assert_eq!(lost, 0, "the start point's cue lost {lost} times in 2000");
        Ok(())
    }

    #[test]
    fn a_held_timeline_taken_into_a_fade_plays_on_there() -> Result<(), Box<dyn Error>> {
        // A loop break taking the song's timeline while a start holds it
        // plays it on in the fade: left held there, none of its cues would
        // fire.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        add_spot(&engine);
        start_song(
            &engine,
            "show \"song\" {\n    @0.000\n    wash: static, color: \"red\", duration: 60s\n    @0.200\n    spot: static, color: \"red\", duration: 60s\n}\n",
        );
        song_frame(&engine, 0.1);
        engine
            .current_song_timeline
            .lock()
            .as_mut()
            .unwrap()
            .hold(true);
        engine.begin_break_fade(Duration::from_secs(10));
        sleep(Duration::from_millis(300));
        song_frame(&engine, 0.3);
        assert!(spot_red(&engine) > 200.0, "the fade's cue at 200 ms fired");
        Ok(())
    }

    #[test]
    fn midi_dmx_held_goes_when_the_next_song_starts() -> Result<(), Box<dyn Error>> {
        // A song start clears the store: what MIDI DMX held, steady, goes
        // too, rather than the rig holding it unwritten through the next
        // song.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        add_spot(&engine);
        midi_red_200(&engine);
        start_song(&engine, SPOT_ONLY);
        send_red_200(&engine);
        song_frame(&engine, 0.5);
        assert_eq!(wash_red(&engine), 200.0);
        engine.stop_lighting_timeline();
        start_song(&engine, SPOT_ONLY);
        song_frame(&engine, 0.1);
        song_frame(&engine, 0.2);
        assert_eq!(wash_red(&engine), 0.0, "the next song's, not the last's");
        Ok(())
    }

    #[test]
    fn a_song_stopped_while_off_fades_to_dark() -> Result<(), Box<dyn Error>> {
        // With the mode Off, the song's last frame fades, not holds.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "300ms"))?;
        engine.set_ambient_mode(AmbientMode::Off);
        start_song(&engine, RED);
        assert_eq!(song_frame(&engine, 0.5), (255.0, 0.0, 0.0));
        engine.stop_lighting_timeline();
        engine.idle_ambient(None, true);
        let first = tick(&engine);
        assert!(first.0 > 200.0, "fades from the song: {first:?}");
        sleep(Duration::from_millis(350));
        assert_eq!(tick(&engine), (0.0, 0.0, 0.0));
        // Going idle again changes nothing.
        engine.idle_ambient(None, true);
        assert_eq!(tick(&engine), (0.0, 0.0, 0.0));
        Ok(())
    }

    #[test]
    fn an_ending_while_off_fades_at_its_own_length() -> Result<(), Box<dyn Error>> {
        // Ambient's short fade_out does not cut across a graceful ending's.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        engine.set_ambient_mode(AmbientMode::Off);
        start_song(&engine, RED);
        assert_eq!(song_frame(&engine, 0.5), (255.0, 0.0, 0.0));
        // The ending's lights cross to dark over a second, as Stop on a
        // looping song does, and the player goes idle at once.
        engine.begin_break_fade(Duration::from_secs(1));
        engine.stop_lighting_timeline();
        engine.idle_ambient(None, true);
        sleep(Duration::from_millis(400));
        let mid = tick(&engine);
        assert!(mid.0 > 60.0, "still fading at the ending's pace: {mid:?}");
        sleep(Duration::from_millis(800));
        assert_eq!(tick(&engine), (0.0, 0.0, 0.0), "dark once it is over");
        Ok(())
    }

    #[test]
    fn an_ending_cut_while_off_still_goes_dark() -> Result<(), Box<dyn Error>> {
        // A second Stop hurries the ending's fade rather than freezing its
        // frame.
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "100ms"))?;
        engine.set_ambient_mode(AmbientMode::Off);
        start_song(&engine, RED);
        assert_eq!(song_frame(&engine, 0.5), (255.0, 0.0, 0.0));
        engine.begin_break_fade(Duration::from_secs(10));
        engine.stop_lighting_timeline();
        engine.idle_ambient(None, true);
        sleep(Duration::from_millis(200));
        let mid = tick(&engine);
        assert!(mid.0 > 200.0, "still fading at the ending's pace: {mid:?}");
        // The cut: the ending's lights hurry to dark, and the player goes
        // idle again.
        engine.cut_break_fade_lights();
        engine.idle_ambient(None, true);
        let cut = tick(&engine);
        assert!(cut.0 > 200.0, "no jump at the cut: {cut:?}");
        sleep(Duration::from_millis(300));
        assert_eq!(tick(&engine), (0.0, 0.0, 0.0), "dark over fade_out");
        Ok(())
    }

    #[test]
    fn off_while_fading_in_takes_the_last_songs_frame_dark_too() -> Result<(), Box<dyn Error>> {
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "2s", "200ms"))?;
        start_song(&engine, RED);
        song_frame(&engine, 0.5);
        engine.stop_lighting_timeline();
        engine.idle_ambient(None, true);
        tick(&engine);
        sleep(Duration::from_millis(200));
        let mid = tick(&engine);
        assert!(mid.0 > 100.0 && mid.2 > 0.0, "part way in: {mid:?}");

        engine.set_ambient_mode(AmbientMode::Off);
        sleep(Duration::from_millis(300));
        assert_eq!(tick(&engine), (0.0, 0.0, 0.0));
        Ok(())
    }

    #[test]
    fn on_with_no_show_to_play_says_so() -> Result<(), Box<dyn Error>> {
        let (_dir, engine) = ambient_engine("show \"ambient\" {", ("0s", "0s", "0s"))?;
        engine.idle_ambient(None, false);
        assert_eq!(engine.ambient_report().state, "off");
        engine.set_ambient_mode(AmbientMode::On);
        let report = engine.ambient_report();
        assert_eq!(
            (report.mode, report.state),
            (AmbientMode::On, "unavailable")
        );
        assert_eq!(report.show, None);
        assert_eq!(tick(&engine), (0.0, 0.0, 0.0));
        Ok(())
    }

    #[test]
    fn ambient_follows_a_venue_reregistration() -> Result<(), Box<dyn Error>> {
        let (_dir, engine) = ambient_engine(BLUE, ("0s", "0s", "0s"))?;
        engine.idle_ambient(None, false);
        assert_eq!(tick(&engine), (0.0, 0.0, 255.0));

        // The wash moves to channels 4-6.
        let mut channels = std::collections::HashMap::new();
        for (name, offset) in [("red", 1), ("green", 2), ("blue", 3)] {
            channels.insert(name.to_string(), offset);
        }
        {
            let mut main = engine.effect_engine.lock();
            main.replace_fixtures(vec![crate::lighting::effects::FixtureInfo::new(
                "wash".to_string(),
                5,
                4,
                "Generic".to_string(),
                channels.into(),
                None,
            )]);
            engine.ambient_follows_rig(&main);
        }
        engine.effects_loop_tick();
        let universe = engine.get_universe(5).unwrap();
        assert_eq!(universe.get_target_value(5), 255.0);
        Ok(())
    }

    #[test]
    fn modes_parse_and_name_themselves() {
        for mode in [AmbientMode::Auto, AmbientMode::On, AmbientMode::Off] {
            assert_eq!(AmbientMode::parse(mode.as_str()), Some(mode));
        }
        assert_eq!(AmbientMode::parse(" ON "), Some(AmbientMode::On));
        assert_eq!(AmbientMode::parse("dim"), None);
    }

    #[test]
    fn an_ambient_show_ending_on_a_freeze_runs_its_written_length() -> Result<(), Box<dyn Error>> {
        let show = "show \"ambient\" {\n    @0.000\n    wash: static, color: \"blue\", \
                    up_time: 1s, hold_time: 1s, layer: midground\n    \
                    @0.500\n    freeze(layer: midground)\n}\n";
        // The loop runs the look's written 2 s. Cut to the freeze's 500 ms,
        // the overlay would restart on the frame the freeze is due, and the
        // freeze would never fire.
        let length = timeline(show).show_end();
        let (_dir, engine) = ambient_engine(show, ("0s", "0s", "0s"))?;
        engine.idle_ambient(None, false);
        sleep(Duration::from_millis(700));
        let until = Instant::now() + Duration::from_millis(1000);
        let mut seen = Vec::new();
        while Instant::now() < until {
            seen.push(tick(&engine).2);
            sleep(Duration::from_millis(20));
        }
        // Once up at the frozen ~50 %, it must stay there.
        let peak = seen.iter().position(|v| *v >= 120.0).expect("ramps up");
        assert!(
            seen[peak..].iter().all(|v| *v >= 120.0),
            "loop length {length:?}; frozen look dropped back to dark: {seen:?}"
        );
        Ok(())
    }
}
