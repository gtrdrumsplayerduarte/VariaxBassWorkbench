//! Shared read policy for the electric Variax 500/700.
//! The test-support build disables native device transports. A native caller
//! of [`read_editable_library`] owns its own closed switch: the library sends
//! only the messages of [`read`], one session for all presets, and no write.

use super::{
    Preset, VariaxRequest,
    backup::check_program_checksum,
    procedures::{self, PROGRAM_BYTES},
    span_read::read_active_spans,
};
use crate::{
    gate::Operation,
    identity::Identity,
    session::{Link, Path, Request, Session},
};

const FACTORY_WORDS: usize = 873;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Factory,
    Editable,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReadResult {
    /// The loader refreshes only this prefix. The remaining buffer is stale.
    Factory(Vec<u32>),
    /// All 1,092 words have passed the stored checksum.
    Editable(Box<[u8; PROGRAM_BYTES]>),
}

#[derive(Clone, Copy, Debug)]
struct Select {
    preset: Preset,
    source: Source,
}

impl Request for Select {
    fn bytes(self) -> Vec<u8> {
        let mut number = self.preset.program_number();
        if self.source == Source::Factory && (1..=10).contains(&self.preset.bank()) {
            number -= 55;
        }
        vec![0xc0, number]
    }

    fn path(self) -> Path {
        Path::VariaxViaPodxt
    }

    fn operation(self) -> Operation {
        Operation::VariaxPresetSwitch
    }
}

/// Run the bounded synthetic read and return data only after checked release.
/// The caller provides an already selected family identity and the fake link.
pub fn read<L: Link>(
    mut session: Session<'_, L>,
    identity: &Identity,
    preset: Preset,
    source: Source,
    release: impl FnOnce(L) -> Result<(), String>,
) -> Result<ReadResult, String> {
    let read = (|| {
        if !identity.is_line6() || (identity.family, identity.member) != (7, 0) {
            return Err("wrong electric Variax family".into());
        }
        if session.link.path() != Path::VariaxViaPodxt
            || !session.allows(Operation::VariaxRead)
            || !session.allows(Operation::VariaxPresetSwitch)
        {
            return Err("synthetic Variax read is unavailable on this route".into());
        }
        session.send(VariaxRequest::SessionOn)?;
        let result = (|| {
            session.send(Select { preset, source })?;
            let mut words = [0; 1092];
            read_active_spans(
                &mut session,
                &procedures::chunks(),
                || false,
                |reply| {
                    let start = usize::from(reply.span.start());
                    words[start..start + reply.words.len()].copy_from_slice(&reply.words);
                    Ok(())
                },
            )?;
            match source {
                Source::Factory => Ok(ReadResult::Factory(words[..FACTORY_WORDS].to_vec())),
                Source::Editable => {
                    let packed = procedures::pack(&words);
                    check_program_checksum(&packed)?;
                    Ok(ReadResult::Editable(Box::new(packed)))
                }
            }
        })();
        let off = session.send(VariaxRequest::SessionOff);
        match (result, off) {
            (Ok(value), Ok(())) => Ok(value),
            (Err(error), Ok(())) | (Ok(_), Err(error)) => Err(error),
            (Err(error), Err(off)) => Err(format!("{error}; session cleanup failed: {off}")),
        }
    })();
    let closed = release(session.link);
    match (read, closed) {
        (Ok(value), Ok(())) => Ok(value),
        (Err(error), Ok(())) | (Ok(_), Err(error)) => Err(error),
        (Err(error), Err(close)) => Err(format!("{error}; checked release failed: {close}")),
    }
}

/// The editable programs from [`read_editable_library`], in preset order.
#[derive(Debug, Default)]
pub struct EditableLibrary {
    /// Programs that passed their stored checksum.
    pub programs: Vec<(Preset, Box<[u8; PROGRAM_BYTES]>)>,
    /// Why the sweep stopped before all 60 presets, if it did.
    pub stopped: Option<String>,
}

impl EditableLibrary {
    pub fn complete(&self) -> bool {
        self.stopped.is_none() && self.programs.len() == Preset::all().count()
    }
}

/// Read every editable stored program of an electric Variax 500/700 in one
/// session: session on, then for each preset its program change and the
/// bounded span reads, then session off. Each program must pass its stored
/// checksum. The guitar is left on the last preset read. Nothing is written.
/// A failed preset stops the sweep; the programs already read are kept.
pub fn read_editable_library<L: Link>(
    session: &mut Session<'_, L>,
    identity: &Identity,
    mut stopping: impl FnMut() -> bool,
    mut progress: impl FnMut(Preset),
) -> Result<EditableLibrary, String> {
    if !identity.is_line6() || (identity.family, identity.member) != (7, 0) {
        return Err("wrong electric Variax family".into());
    }
    if session.link.path() != Path::VariaxViaPodxt
        || !session.allows(Operation::VariaxRead)
        || !session.allows(Operation::VariaxPresetSwitch)
    {
        return Err("electric Variax read is unavailable on this route".into());
    }
    session.send(VariaxRequest::SessionOn)?;
    let mut library = EditableLibrary::default();
    for preset in Preset::all() {
        if stopping() {
            library.stopped = Some("Electric Variax library read cancelled.".into());
            break;
        }
        let read = session
            .send(Select {
                preset,
                source: Source::Editable,
            })
            .and_then(|()| {
                let mut words = [0; 1092];
                read_active_spans(session, &procedures::chunks(), &mut stopping, |reply| {
                    let start = usize::from(reply.span.start());
                    words[start..start + reply.words.len()].copy_from_slice(&reply.words);
                    Ok(())
                })?;
                let packed = procedures::pack(&words);
                check_program_checksum(&packed)?;
                Ok(Box::new(packed))
            });
        match read {
            Ok(program) => {
                library.programs.push((preset, program));
                progress(preset);
            }
            Err(error) => {
                library.stopped = Some(format!(
                    "{} {}: {error}",
                    preset.bank_name(),
                    preset.slot() + 1
                ));
                break;
            }
        }
    }
    if let Err(off) = session.send(VariaxRequest::SessionOff) {
        // Keep the programs already read; report the cleanup with the stop.
        library.stopped = Some(match library.stopped.take() {
            Some(error) => format!("{error}; session cleanup failed: {off}"),
            None => format!("Session cleanup failed: {off}"),
        });
    }
    Ok(library)
}
