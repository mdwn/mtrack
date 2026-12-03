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

//! The venue and fixture type writers of the web UI and MCP: the one rule's
//! plan and write ([`crate::lighting::writes`]) with their refusals answered
//! as an HTTP status and body ([`Answer`]), and the listings' owners. Both
//! kinds, and both surfaces, go through here ([`save_venue`],
//! [`save_fixture_type`], [`delete_venue`], [`delete_fixture_type`]), so a
//! venue and a fixture type are saved, renamed and deleted alike, whoever
//! asks.

// A refusal is an [`Answer`], which is large.
#![allow(clippy::result_large_err)]

use std::path::{Path, PathBuf};

use axum::Json;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::json;

use super::lighting_api::{
    VENUE_WRITES, content_version, stale_venue_response, validate_lighting_name,
    validate_lighting_name_to_write, validate_referential_archives,
};
use crate::lighting;
use crate::lighting::files::{self, Editable, Kind, Owner, ReadOnly, Refusal};
use crate::webui::wire::fixture_types::{LightingOwner, Rename};

type Response = axum::response::Response;

/// A refusal or failure of a venue or fixture type write: an HTTP status
/// and a body, `{error, ...}`. MCP gives the same `error` and the same body;
/// gRPC maps the status to a code.
#[derive(Debug)]
pub(crate) struct Answer {
    pub status: StatusCode,
    pub body: serde_json::Value,
}

impl Answer {
    /// The answer `{error: message}` with `status`.
    pub(crate) fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Answer {
            status,
            body: json!({"error": message.into()}),
        }
    }

    /// A 400 saying `message`.
    pub(crate) fn bad(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    /// What the answer says: its `error`, else its `errors` (a validation
    /// answer's list), one after another.
    pub(crate) fn message(&self) -> String {
        match (&self.body["error"], &self.body["errors"]) {
            (serde_json::Value::String(error), _) => error.clone(),
            (_, serde_json::Value::Array(errors)) => errors
                .iter()
                .map(|e| e.as_str().map_or_else(|| e.to_string(), str::to_string))
                .collect::<Vec<_>>()
                .join("; "),
            _ => String::new(),
        }
    }

    /// A writer's answer, as its HTTP response carries it: for a surface
    /// that is not HTTP to give the same refusal.
    pub(crate) async fn of_response(response: Response) -> Self {
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or(serde_json::Value::Null);
        Answer { status, body }
    }
}

/// A path that is not safe, as an answer.
impl From<super::super::safe_path::SafePathError> for Answer {
    fn from(e: super::super::safe_path::SafePathError) -> Self {
        use super::super::safe_path::SafePathError;
        let status = match &e {
            SafePathError::NotFound => StatusCode::NOT_FOUND,
            SafePathError::OutsideRoot => StatusCode::FORBIDDEN,
            SafePathError::InvalidName => StatusCode::BAD_REQUEST,
            SafePathError::RootNotFound | SafePathError::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        Answer::new(status, e.to_string())
    }
}

/// A failed song lookup, by the one table from its kind to a status.
impl From<crate::songs::SongLookupError> for Answer {
    fn from(e: crate::songs::SongLookupError) -> Self {
        use crate::util::FaultKind;
        let status = match e.kind() {
            FaultKind::NotFound => StatusCode::NOT_FOUND,
            FaultKind::Precondition => StatusCode::CONFLICT,
            FaultKind::Invalid => StatusCode::BAD_REQUEST,
            FaultKind::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        };
        Answer::new(status, e.to_string())
    }
}

impl IntoResponse for Answer {
    fn into_response(self) -> Response {
        (self.status, Json(self.body)).into_response()
    }
}

impl From<Answer> for Response {
    fn from(answer: Answer) -> Self {
        answer.into_response()
    }
}

/// An owner as the listings carry it.
pub(crate) fn wire_owner(kind: Kind, dir: &Path, owner: &Owner) -> LightingOwner {
    LightingOwner {
        file: lighting::project_files::display_in(dir, &owner.path),
        editable: owner.editable == Editable::Editable,
        reason: owner.reason(kind, dir),
    }
}

/// The 409 for a write to a name whose file is not its alone: the reason,
/// the file, and what else is there (`others`), or the other files
/// declaring it (`files`), or why it does not parse (`parse_error`).
pub(super) fn read_only_answer(kind: Kind, dir: &Path, owner: &Owner) -> Answer {
    let shown = |p: &Path| lighting::project_files::display_in(dir, p);
    let mut body = json!({
        "error": owner.reason(kind, dir).unwrap_or_default(),
        "file": shown(&owner.path),
        "read_only": true,
    });
    if let Editable::ReadOnly(why) = &owner.editable {
        match why {
            ReadOnly::Duplicate { files } => {
                body["files"] = json!(files.iter().map(|f| shown(f)).collect::<Vec<_>>());
            }
            ReadOnly::Shared { others } => body["others"] = json!(others),
            ReadOnly::Mixed { others } => {
                body["others"] = json!(others.iter().map(ToString::to_string).collect::<Vec<_>>());
            }
            ReadOnly::Unparseable { error } => body["parse_error"] = json!(error),
        }
    }
    Answer {
        status: StatusCode::CONFLICT,
        body,
    }
}

use crate::lighting::writes::{Changes, Refused, WriteError};
pub(super) use crate::lighting::writes::{Plan, Save};

/// The status every web answer to a refusal of the one rule takes: 404 for
/// a rename of a name no file declares, 500 for a file or directory that
/// cannot be read, 409 for the rest (a read-only file, a taken name or
/// file, a `.light` upgrade whose file is there).
pub(crate) fn refused_status(refused: &Refused) -> StatusCode {
    match refused {
        Refused::NotFound { .. } => StatusCode::NOT_FOUND,
        Refused::Claim(refusal) => claim_status(refusal),
        Refused::Unreadable { .. } => StatusCode::INTERNAL_SERVER_ERROR,
        Refused::ReadOnly { .. } | Refused::UpgradeTaken { .. } => StatusCode::CONFLICT,
    }
}

/// [`refused_status`] for a name [`files::claim_new`],
/// [`files::claim_record_for`] or [`files::name_free`] refused.
pub(crate) fn claim_status(refusal: &Refusal) -> StatusCode {
    match refusal {
        Refusal::Unreadable { .. } => StatusCode::INTERNAL_SERVER_ERROR,
        _ => StatusCode::CONFLICT,
    }
}

/// The status of a failed write: 409 for a file to be made that appeared
/// since it was claimed, or one to be rewritten that was removed since it
/// was read; 500 otherwise.
pub(crate) fn write_status(e: &WriteError) -> StatusCode {
    // Both are a change made by someone else meanwhile.
    match e.cause() {
        WriteError::Exists { .. } | WriteError::Gone { .. } => StatusCode::CONFLICT,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// An importer's error (GDTF or MVR, an inspection too) as an answer: the
/// status, by [`refused_status`], [`claim_status`] and [`write_status`] for a
/// refusal of the one rule or a write, 409 for a library archive of the same
/// name with other bytes, and 400 for anything else; and `{error, kind}`,
/// `kind` saying which refusal it is so a client can offer the right way on,
/// never guessing from the status: `venue` (the venue's name or file: another
/// name may do), `record` (an embedded GDTF's record file), `library` (an
/// archive file name), `name` (a fixture type name or its file), `write` (a
/// file that could not be written), and `unreadable` (a file or directory that
/// could not be read, which no other name gets past).
pub(crate) fn import_error(
    e: &(dyn std::error::Error + 'static),
) -> (StatusCode, serde_json::Value) {
    // An unreadable file or directory is no other name's to get past.
    let kind_of = |refusal: &Refusal, fallback: &'static str| match refusal {
        Refusal::Unreadable { .. } => "unreadable",
        _ => fallback,
    };
    let (status, kind) = if let Some(venue) = e.downcast_ref::<lighting::import::VenueRefused>() {
        let kind = match &venue.refused {
            Refused::Unreadable { .. } => "unreadable",
            Refused::Claim(refusal) => kind_of(refusal, "venue"),
            _ => "venue",
        };
        (refused_status(&venue.refused), Some(kind))
    } else if let Some(record) = e.downcast_ref::<lighting::import::RecordRefused>() {
        (
            claim_status(&record.refusal),
            Some(kind_of(&record.refusal, "record")),
        )
    } else if let Some(refusal) = e.downcast_ref::<Refusal>() {
        (claim_status(refusal), Some(kind_of(refusal, "name")))
    } else if let Some(write) = e.downcast_ref::<WriteError>() {
        (write_status(write), Some("write"))
    } else if e.downcast_ref::<lighting::import::LibraryClash>().is_some() {
        (StatusCode::CONFLICT, Some("library"))
    } else {
        (StatusCode::BAD_REQUEST, None)
    };
    let mut body = json!({"error": e.to_string()});
    if let Some(kind) = kind {
        body["kind"] = json!(kind);
    }
    (status, body)
}

/// [`Save::plan`], a refusal as an [`Answer`], with the
/// status [`refused_status`] gives; a read-only file's 409 also carries the
/// file and what else is in it.
pub(super) fn plan(save: &Save<'_>) -> Result<Plan, Answer> {
    save.plan().map_err(|refused| match refused {
        Refused::ReadOnly { kind, dir, owner } => read_only_answer(kind, &dir, &owner),
        other => Answer::new(refused_status(&other), other.to_string()),
    })
}

/// [`crate::lighting::writes::write`], a failure answered with the status
/// [`write_status`] gives.
pub(super) fn write(plan: &Plan, content: &str) -> Result<(), Answer> {
    crate::lighting::writes::write(plan, content)
        .map(|_| ())
        .map_err(|e| Answer::new(write_status(&e), e.to_string()))
}

/// The file a delete of `name` removes: its owner's, when that is the
/// name's alone. `Ok(None)`: no file declares it.
fn deletable(
    kind: Kind,
    dir: &Path,
    record: &files::Record,
    name: &str,
) -> Result<Option<PathBuf>, Answer> {
    match record.owner(name) {
        None => Ok(None),
        Some(owner) if owner.editable == Editable::Editable => Ok(Some(owner.path)),
        Some(owner) => Err(read_only_answer(kind, dir, &owner)),
    }
}

/// The 400 for a text body mtrack would not take as the whole file of
/// `name`: it must read as the loader reads it and declare `name` and
/// nothing else, as an editable file holds (`mtrack_core::edit`'s `put`).
pub(super) fn require_put(kind: Kind, name: &str, text: &str) -> Result<(), Answer> {
    match kind {
        Kind::Venue => mtrack_core::edit::venue::put(text, name),
        Kind::FixtureType => mtrack_core::edit::fixture_type::put(text, name),
    }
    .map(|_| ())
    .map_err(|wrong| Answer::bad(wrong.join("; ")))
}

/// A change made from the file as it is: `None` for a name no file
/// declares yet.
pub(crate) type Edit = Box<dyn FnOnce(Option<&str>) -> Result<String, Answer> + Send>;

/// A change of an existing name's file, as it is.
pub(crate) type Patch = Box<dyn FnOnce(&str) -> Result<String, Answer> + Send>;

/// What a save writes: always the whole of the name's file, which must
/// declare that one name and nothing else ([`require_put`]).
pub(crate) enum Body {
    /// The whole new file.
    Text(String),
    /// The new file made from the current one under the write lock (the
    /// venue editor's JSON: patched in, so comments and layout survive).
    Edit(Edit),
    /// The current file changed (MCP's string patch): only a name a file
    /// declares (404 otherwise).
    Patch(Patch),
}

impl Body {
    /// The body's text, given the file as it is (`None` for a new name),
    /// when it is not known before.
    fn text(self, kind: Kind, name: &str, current: Option<&[u8]>) -> Result<String, Answer> {
        let current = match current {
            Some(bytes) => Some(std::str::from_utf8(bytes).map_err(|_| {
                Answer::bad(format!("the {}'s file is not valid UTF-8", kind.noun()))
            })?),
            None => None,
        };
        match self {
            Body::Text(text) => Ok(text),
            Body::Edit(edit) => edit(current),
            Body::Patch(patch) => patch(current.ok_or_else(|| not_found(kind, name))?),
        }
    }
}

/// The 404 for a name no file declares.
fn not_found(kind: Kind, name: &str) -> Answer {
    let noun = match kind {
        Kind::Venue => "Venue",
        Kind::FixtureType => "Fixture type",
    };
    Answer::new(StatusCode::NOT_FOUND, format!("{noun} not found: {name}"))
}

/// Whether venue text needs a `.venue` file
/// (`mtrack_core::edit::venue::needs_venue_file`); 400 when it does not parse.
fn venue_text_needs_new_format(text: &str) -> Result<bool, Answer> {
    mtrack_core::edit::venue::text_needs_venue_file(text)
        .map_err(|e| Answer::bad(format!("Invalid venue DSL: {e}")))
}

/// What a save wrote.
pub(crate) struct Saved {
    /// The file written.
    pub file: PathBuf,
    /// The file it replaced, as it was; `None` for a new name.
    pub before: Option<String>,
    /// What was written.
    pub text: String,
    /// What a fixture type's rename retyped in the venues.
    pub rename: Option<Rename>,
    /// The config files a venue's rename brought to its new name:
    /// `mtrack.yaml` and profile files.
    pub profiles: Vec<PathBuf>,
}

impl Saved {
    fn of(plan: &Plan, text: String, rename: Option<Rename>) -> Self {
        Saved {
            file: plan.write.path().to_path_buf(),
            before: plan
                .current
                .as_deref()
                .map(|b| String::from_utf8_lossy(b).into_owned()),
            text,
            rename,
            profiles: Vec::new(),
        }
    }
}

/// The names a save is given, checked as file names.
fn validate_names(name: &str, from: Option<&str>) -> Result<(), Answer> {
    validate_lighting_name(name)?;
    from.map_or(Ok(()), validate_lighting_name)
}

/// The directory `dir`, made when it is not there and inside `project`
/// ([`super::helpers::make_configured_dir`]), once a save's text has passed
/// its checks: a refused save makes nothing.
fn made(dir: &Path, project: &Path) -> Result<PathBuf, Answer> {
    super::helpers::make_configured_dir(dir, project)
        .map_err(|(status, message)| Answer::new(status, message))
}

/// A save of one venue.
pub(crate) struct VenueSave {
    /// The project, which the venues directory must be inside.
    pub project: PathBuf,
    /// The venues directory, made by the save when it is not there.
    pub dir: PathBuf,
    pub name: String,
    /// A rename's old name.
    pub from: Option<String>,
    /// The version (`If-Match`) the save was made against, when one was
    /// sent: refused (409) when it is not the file's.
    pub expected: Option<String>,
    /// Whether the new text needs a `.venue`, when the caller knows (the
    /// editor's JSON venue); otherwise read from the text.
    pub needs_new_format: Option<bool>,
    pub body: Body,
    /// The player's config, `mtrack.yaml`: a rename brings it, and each file
    /// of its profiles folder, to name the new name wherever a profile names
    /// the old one as its current venue. None for a save with no config.
    pub config: Option<PathBuf>,
}

/// Saves one venue by the one rule for venue files: a new name claimed at
/// `<venues dir>/<stem>.venue`; an existing one written only where its file
/// is that venue's alone (409 with the file and why otherwise); a rename
/// moving a file at the old name's canonical place to the new name's, and
/// renaming any other in place; a `.light` whose text needs the newer
/// format moved to its own stem's `.venue`. What was written, or the
/// answer. Holds the venue write lock: called from a blocking task.
pub(crate) fn save_venue(save: VenueSave) -> Result<Saved, Answer> {
    let VenueSave {
        project,
        dir,
        name,
        from,
        expected,
        needs_new_format,
        body,
        config,
    } = save;
    validate_names(&name, from.as_deref())?;
    let mut needs = needs_new_format;
    if let Body::Text(text) = &body {
        require_put(Kind::Venue, &name, text)?;
        if needs.is_none() {
            needs = Some(venue_text_needs_new_format(text)?);
        }
    }
    let dir = made(&dir, &project)?;
    let _guard = VENUE_WRITES.blocking_lock();
    let record = lighting::project_files::venues(&dir).record;
    let save = Save {
        kind: Kind::Venue,
        dir: &dir,
        record: &record,
        library: &[],
        name: &name,
        from: from.as_deref(),
        needs_new_format: needs.unwrap_or(false),
    };
    if matches!(body, Body::Patch(_)) && save.owner().is_none() {
        return Err(not_found(Kind::Venue, save.subject()));
    }
    let mut plan = plan(&save)?;
    validate_lighting_name_to_write(&name, !plan.names_anew(save.renaming()))?;
    if let Some(expected) = &expected {
        let current = plan.current.as_deref().map(content_version);
        if current.as_deref() != Some(expected.as_str()) {
            return Err(stale_venue_response(save.subject(), current));
        }
    }
    let text = body.text(Kind::Venue, save.subject(), plan.current.as_deref())?;
    // What is written is this venue's file alone, whichever way it came.
    require_put(Kind::Venue, &name, &text)?;
    // Planned before the text was known: planned again for the format.
    if needs.is_none() && venue_text_needs_new_format(&text)? {
        plan = self::plan(&Save {
            needs_new_format: true,
            ..save
        })?;
    }
    let renamed_from = from.as_deref().filter(|_| save.renaming());
    let (Some(from), Some(config)) = (renamed_from, config) else {
        write(&plan, &text)?;
        return Ok(Saved::of(&plan, text, None));
    };
    // Every profile naming the old name names the new one, written with the
    // venue's file and put back with it if any write fails: a profile left
    // naming the old name would load with no venue.
    let _profiles = super::profiles::PROFILE_WRITES
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let profiles = profiles_naming(&config, from, &name)?;
    Changes::all_or_nothing(|changes| {
        changes.plan(&plan, &text)?;
        for edit in &profiles {
            let shown = lighting::project_files::display_in(&project, &edit.path);
            changes.rewrite(&edit.path, edit.text.as_bytes(), edit.was.as_bytes(), shown)?;
        }
        changes.retire(&plan)
    })
    .map_err(|e| Answer::new(write_status(&e), e.to_string()))?;
    let mut saved = Saved::of(&plan, text, None);
    saved.profiles = profiles.into_iter().map(|edit| edit.path).collect();
    Ok(saved)
}

/// The config at `config` and each file of its profiles folder, brought to
/// name the venue `to` wherever a profile names `from` as its current
/// venue, by mtrack-core's rename ([`mtrack_core::edit::venue::profiles_renamed`]).
fn profiles_naming(
    config: &Path,
    from: &str,
    to: &str,
) -> Result<Vec<mtrack_core::edit::venue::FileEdit>, Answer> {
    let unreadable = |path: &Path, e: &dyn std::fmt::Display| {
        Answer::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("{} could not be read: {e}", path.display()),
        )
    };
    // codeql[rust/path-injection] the config path is set at startup, not user input.
    let config_text = match std::fs::read_to_string(config) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(unreadable(config, &e)),
    };
    let dir = crate::config::Player::deserialize_raw(config)
        .ok()
        .and_then(|player| player.resolved_profiles_dir(config))
        .filter(|dir| dir.is_dir());
    let mut profiles = Vec::new();
    if let Some(dir) = dir {
        let listed =
            mtrack_core::config::list_profile_files(&dir).map_err(|e| unreadable(&dir, &e))?;
        for path in listed {
            // codeql[rust/path-injection] listed from the config's own profiles folder.
            let text = std::fs::read_to_string(&path).map_err(|e| unreadable(&path, &e))?;
            profiles.push((path, text));
        }
    }
    mtrack_core::edit::venue::profiles_renamed(
        from,
        to,
        config_text.as_deref().map(|text| (config, text)),
        &profiles,
    )
    .map_err(|e| Answer::bad(e.to_string()))
}

/// A save of one fixture type.
pub(crate) struct TypeSave {
    /// The project root, canonical, which the fixture types directory must
    /// be inside.
    pub root: PathBuf,
    /// The fixture types directory, made by the save when it is not there.
    pub dir: PathBuf,
    /// The venues directory a rename retypes.
    pub venues_dir: PathBuf,
    pub name: String,
    /// A rename's old name.
    pub from: Option<String>,
    /// The form asked for: `fixture` moves a `.light` to a `.fixture`;
    /// `light` keeps a `.light` and is refused for a `.fixture`.
    pub ext: Option<&'static str>,
    /// The body came from the channel-map form, which saves only a type it
    /// can say all of.
    pub from_form: bool,
    pub body: Body,
}

/// The checks a fixture type's new text passes before it is written: it
/// parses, declares this one type and nothing else, and any GDTF it names
/// is a file in the project; and whether it needs a `.fixture` (`ext`
/// `fixture`, rich channels or a GDTF reference: the extension is the
/// version marker, and such a type in a `.light` is skipped by the loader).
fn type_text_checks(
    root: &Path,
    name: &str,
    text: &str,
    ext: Option<&str>,
) -> Result<bool, Answer> {
    require_put(Kind::FixtureType, name, text)?;
    let types =
        mtrack_core::edit::fixture_type::read(text).map_err(|e| Answer::bad(e.to_string()))?;
    validate_referential_archives(root, &types)?;
    Ok(ext == Some("fixture")
        || types
            .values()
            .any(mtrack_core::edit::fixture_type::needs_fixture_file))
}

/// Saves one fixture type by the one rule for type files, as
/// [`save_venue`] saves a venue; a new name also may not take an unrecorded
/// library type's. A rename retypes every venue line naming the old name in
/// `venues_dir`, planned in full and refused (nothing written) when any
/// venue file cannot be; the answer is what it changed. Holds the venue
/// write lock: called from a blocking task.
pub(crate) fn save_fixture_type(save: TypeSave) -> Result<Saved, Answer> {
    let TypeSave {
        root,
        dir,
        venues_dir,
        name,
        from,
        ext,
        from_form,
        body,
    } = save;
    validate_names(&name, from.as_deref())?;
    let needs = match &body {
        Body::Text(text) => Some(type_text_checks(&root, &name, text, ext)?),
        _ => None,
    };
    let dir = made(&dir, &root)?;
    // Held from reading the files to writing one: a type added to the file
    // between the two would be lost.
    let _guard = VENUE_WRITES.blocking_lock();
    let project = lighting::project_files::fixture_types(&root, Some(&dir));
    let save = Save {
        kind: Kind::FixtureType,
        dir: &dir,
        record: &project.files.record,
        library: &project.library.types,
        name: &name,
        from: from.as_deref(),
        needs_new_format: needs.unwrap_or(false),
    };
    if matches!(body, Body::Patch(_)) && save.owner().is_none() {
        return Err(not_found(Kind::FixtureType, save.subject()));
    }
    let mut plan = plan(&save)?;
    validate_lighting_name_to_write(&name, !plan.names_anew(save.renaming()))?;
    if let Some(existing) = project.files.get(save.subject()) {
        let shown = lighting::project_files::display_in(&dir, &existing.file);
        // The channel-map form saves only a type it can say all of:
        // anything more (comments, a strobe curve, special cases, movement
        // limits, rich channels, a GDTF source) would be lost.
        if from_form {
            let expresses = plan
                .current
                .as_deref()
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
                .is_some_and(|text| {
                    mtrack_core::edit::fixture_type::form_expresses(text, save.subject())
                });
            if !expresses {
                return Err(Answer::bad(format!(
                    "fixture type \"{}\" in {shown} holds more than the channel-map editor can \
                     express; edit this type as text",
                    save.subject(),
                )));
            }
        }
        let is_fixture = existing
            .file
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("fixture"));
        if ext == Some("light") && is_fixture {
            return Err(Answer::bad(format!(
                "fixture type \"{}\" is in {shown}, a .fixture file; it is not written back as a \
                 .light",
                save.subject(),
            )));
        }
    }
    let text = body.text(Kind::FixtureType, save.subject(), plan.current.as_deref())?;
    // Planned before the text was known: planned again for the format.
    if needs.is_none() && type_text_checks(&root, &name, &text, ext)? {
        plan = self::plan(&Save {
            needs_new_format: true,
            ..save
        })?;
    }
    // A rename is the fixture settings' rename: every venue line naming
    // the old name is retyped, planned in full first, and refused (so
    // nothing is written) when any venue file cannot be.
    let retype = match from.as_deref().filter(|old| *old != name) {
        Some(old) => {
            let retype = super::fixture_settings::plan_venue_retype(
                &venues_dir,
                old,
                Some(&name),
                &Default::default(),
            )
            .map_err(|(status, message)| Answer::new(status, message))?;
            Some((old.to_string(), retype))
        }
        None => None,
    };
    match &retype {
        // The type and its venues are written together, and put back
        // together if any write fails.
        Some((_, retype)) => {
            super::fixture_settings::write_type_save(&dir, &[], &plan, &text, retype)
                .map_err(|(status, message)| Answer::new(status, message))?
        }
        None => write(&plan, &text)?,
    }
    let rename = retype.map(|(old, retype)| retype.summary(&old, &name));
    Ok(Saved::of(&plan, text, rename))
}

/// Deletes the venue `name`'s file: only one that is the venue's alone
/// (409 otherwise, with the file and why; 404 when no file declares it).
/// Holds the venue write lock from reading the files to deleting one: a
/// save adding another venue to it between the two would be lost.
/// Called from a blocking task.
pub(crate) fn delete_venue(dir: &Path, name: &str) -> Result<PathBuf, Answer> {
    validate_lighting_name(name)?;
    let _guard = VENUE_WRITES.blocking_lock();
    let record = lighting::project_files::venues(dir).record;
    let path =
        deletable(Kind::Venue, dir, &record, name)?.ok_or_else(|| not_found(Kind::Venue, name))?;
    std::fs::remove_file(&path).map_err(|e| {
        Answer::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to delete venue: {e}"),
        )
    })?;
    Ok(path)
}

/// What a fixture type delete removed: the type's file (`None` for an
/// unrecorded library type, whose archive is the type), the archive
/// removed (project-relative), and whether a GDTF archive was kept because
/// another type still uses it.
pub(crate) struct TypeDeleted {
    pub file: Option<PathBuf>,
    pub archive_removed: Option<String>,
    pub archive_kept: bool,
}

/// Deletes the fixture type `name`'s file: only one that is the type's
/// alone (409 otherwise, with the file and why). A GDTF type's archive goes
/// with its record when no other type uses it; a GDTF in the library with
/// no record is its archive, deleted. 404 when neither has the name. Holds
/// the venue write lock, as [`delete_venue`] does. Called from a blocking
/// task.
pub(crate) fn delete_fixture_type(
    root: &Path,
    dir: &Path,
    name: &str,
) -> Result<TypeDeleted, Answer> {
    let failed = |e: std::io::Error| {
        Answer::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Failed to delete fixture type: {e}"),
        )
    };
    validate_lighting_name(name)?;
    let _guard = VENUE_WRITES.blocking_lock();
    let read = lighting::project_files::type_files(dir);
    let Some(file) = deletable(Kind::FixtureType, dir, &read.record, name)? else {
        // A GDTF in the library with no record is a fixture of its own;
        // deleting it is deleting the archive.
        let library = lighting::library::unrecorded_types(root, Some(dir));
        let found = library
            .get(name)
            .ok_or_else(|| not_found(Kind::FixtureType, name))?;
        std::fs::remove_file(root.join(&found.archive)).map_err(failed)?;
        return Ok(TypeDeleted {
            file: None,
            archive_removed: Some(found.archive.clone()),
            archive_kept: false,
        });
    };
    // A GDTF fixture's archive is mtrack's to keep, not the user's: read
    // which one this type uses before its record goes.
    let archive = read
        .get(name)
        .and_then(|declared| declared.item.source().cloned());
    std::fs::remove_file(&file).map_err(failed)?;
    let (archive_removed, archive_kept) = match archive {
        Some(source) => remove_unused_archive(root, dir, &source.path),
        None => (None, false),
    };
    Ok(TypeDeleted {
        file: Some(file),
        archive_removed,
        archive_kept,
    })
}

/// After a GDTF fixture's record is deleted: its archive in
/// `lighting/library/`, removed when no other fixture type in `types_dir`
/// uses it — otherwise archives the user cannot see pile up. Returns the
/// removed archive (project-relative) and whether it was kept because
/// another type still uses it. An archive outside the library is never
/// touched, and neither is the expansion cache (it is keyed by content and
/// rebuilt on demand).
fn remove_unused_archive(
    root: &Path,
    types_dir: &Path,
    archive_rel: &str,
) -> (Option<String>, bool) {
    let library = root.join(lighting::library::LIBRARY_DIR);
    let Ok(target) = root.join(archive_rel).canonicalize() else {
        return (None, false);
    };
    let in_library = library
        .canonicalize()
        .is_ok_and(|library| target.starts_with(library));
    if !in_library {
        return (None, false);
    }
    let still_used = lighting::import::existing_types(types_dir)
        .values()
        .flatten()
        .any(|other| {
            root.join(other)
                .canonicalize()
                .is_ok_and(|other| other == target)
        });
    if still_used {
        return (None, true);
    }
    match std::fs::remove_file(&target) {
        Ok(()) => (Some(archive_rel.to_string()), false),
        Err(e) => {
            tracing::warn!(error = %e, "could not remove a deleted fixture's GDTF archive");
            (None, false)
        }
    }
}

/// Every name of `kind` in `dir` with its owner, and every file there that
/// does not parse, as the loader read them ([`files::Record::listing`]):
/// `{name, file, editable, reason}`, `name` null for a file that does not
/// parse. What MCP's listings give.
pub(crate) fn owners_listing(kind: Kind, dir: &Path, record: &files::Record) -> serde_json::Value {
    let listed: Vec<serde_json::Value> = record
        .listing()
        .into_iter()
        .map(|listed| {
            let owner = wire_owner(kind, dir, &listed.owner);
            json!({
                "name": listed.name,
                "file": owner.file,
                "editable": owner.editable,
                "reason": owner.reason,
            })
        })
        .collect();
    json!(listed)
}
