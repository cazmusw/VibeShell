//! Operation-level support of the packaged codecs. An actual archive may be more restricted.
use super::Format;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FormatOperation {
    Read,
    Extract,
    Test,
    Create,
    Update,
    Comment,
    Repair,
    EncryptData,
    EncryptHeaders,
    Volumes,
    Solid,
    Threads,
    RecoveryRecord,
    Sfx,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Availability {
    Available,
    ReadOnly,
    NeedsComponent,
    Unsupported,
}
#[derive(Clone, Copy, Debug)]
struct Engine {
    worker: bool,
    seven: bool,
    rar: bool,
}
impl Engine {
    fn packaged() -> Self {
        Self {
            worker: super::protocol::available(),
            seven: option_env!("MOSAIC_ARCHIVE_SEVENZIP") == Some("1"),
            rar: option_env!("MOSAIC_ARCHIVE_RAR") == Some("1"),
        }
    }
    fn support(self, format: Format, op: FormatOperation) -> Availability {
        use Availability::*;
        use Format::{Rar, SevenZip, Zip};
        use FormatOperation::*;
        match (format, op) {
            (_, Sfx) => Unsupported,
            (_, _) if !self.worker => NeedsComponent,
            (_, Read | Extract | Test) => Available,
            (Rar, Create | Repair | Solid | Threads | RecoveryRecord) => {
                if self.rar {
                    Available
                } else {
                    NeedsComponent
                }
            }
            (_, Create) | (Zip, Update | Comment | Repair | EncryptData) | (SevenZip, Volumes) => {
                Available
            }
            (SevenZip, EncryptData | EncryptHeaders | Solid | Threads) => {
                if self.seven {
                    Available
                } else {
                    NeedsComponent
                }
            }
            (_, Update) => ReadOnly,
            _ => Unsupported,
        }
    }
}
/// Creation capabilities of the fixed build, not a promise about a particular input.
pub fn format_availability(format: Format, operation: FormatOperation) -> Availability {
    Engine::packaged().support(format, operation)
}
/// Narrow a successful worker inspection, never classify a filename or grant write access
/// to a read-only ZIP. Callers must also apply selection, source, permission and busy gates.
pub fn opened_availability(
    detected: &str,
    members_editable: bool,
    op: FormatOperation,
) -> Availability {
    opened(Engine::packaged(), detected, members_editable, op)
}
fn opened(engine: Engine, detected: &str, editable: bool, op: FormatOperation) -> Availability {
    use Availability::*;
    use FormatOperation::*;
    let detected = detected.to_ascii_lowercase();
    if detected.is_empty() || detected == "unknown" {
        return Unsupported;
    }
    if !engine.worker {
        return NeedsComponent;
    }
    let zip = detected.starts_with("zip");
    match op {
        Read | Extract | Test => Available,
        Update | Comment if zip && editable => Available,
        Update | Comment if zip || op == Update => ReadOnly,
        Repair if zip => Available, // always into a separate copy
        Repair if detected.starts_with("rar") => engine.support(Format::Rar, Repair),
        _ => Unsupported, // creation options are not existing-archive mutation commands
    }
}
pub(super) fn project(format: Format) -> super::Capabilities {
    use FormatOperation::*;
    let engine = Engine::packaged();
    let supports = |op| engine.support(format, op) == Availability::Available;
    super::Capabilities {
        read: supports(Read),
        create: supports(Create),
        update: supports(Update),
        encrypt: supports(EncryptData),
        encrypt_names: supports(EncryptHeaders),
        volumes: supports(Volumes),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Availability::*;
    use Format::*;
    use FormatOperation::*;
    const FREE: Engine = Engine {
        worker: true,
        seven: true,
        rar: false,
    };
    #[test]
    fn rar_writer_is_independent_from_read_and_modifying_existing_archives() {
        let local = Engine { rar: true, ..FREE };
        for op in [Read, Test, Extract] {
            assert_eq!(FREE.support(Rar, op), Available);
        }
        for op in [Create, Repair, RecoveryRecord, Solid, Threads] {
            assert_eq!(FREE.support(Rar, op), NeedsComponent);
            assert_eq!(local.support(Rar, op), Available);
        }
        for engine in [FREE, local] {
            assert_eq!(engine.support(Rar, Update), ReadOnly);
            for op in [Sfx, EncryptData, EncryptHeaders, Volumes, Comment] {
                assert_eq!(engine.support(Rar, op), Unsupported);
            }
        }
    }
    #[test]
    fn tar_and_seven_zip_do_not_inherit_zip_editing_or_recovery() {
        for f in [Tar, TarGz, TarBz2, TarXz, TarZst, TarLz4, SevenZip] {
            for op in [Read, Extract, Test, Create] {
                assert_eq!(FREE.support(f, op), Available);
            }
            assert_eq!(FREE.support(f, Update), ReadOnly);
            for op in [Comment, RecoveryRecord, Repair, Sfx] {
                assert_eq!(FREE.support(f, op), Unsupported);
            }
        }
        for op in [Update, Comment, Repair, EncryptData] {
            assert_eq!(FREE.support(Zip, op), Available);
        }
        for op in [EncryptHeaders, Solid, Volumes, RecoveryRecord, Sfx] {
            assert_eq!(FREE.support(Zip, op), Unsupported);
        }
    }
    #[test]
    fn a_successful_read_does_not_make_an_existing_container_editable() {
        for detected in ["ISO9660", "RAR 5", "POSIX pax interchange format", "7-Zip"] {
            assert_eq!(opened(FREE, detected, true, Extract), Available);
            assert_eq!(opened(FREE, detected, true, Update), ReadOnly);
        }
        assert_eq!(
            opened(FREE, "ZIP 2.0 (deflation)", false, Comment),
            ReadOnly
        );
        assert_eq!(
            opened(FREE, "ZIP 2.0 (deflation)", true, Comment),
            Available
        );
        assert_eq!(opened(FREE, "Unknown", true, Update), Unsupported);
        assert_eq!(opened(FREE, "RAR 5", false, Repair), NeedsComponent);
    }
    #[test]
    fn seven_zip_extended_features_need_the_pinned_component() {
        let minimal = Engine {
            seven: false,
            ..FREE
        };
        for op in [EncryptHeaders, EncryptData, Solid, Threads] {
            assert_eq!(minimal.support(SevenZip, op), NeedsComponent);
            assert_eq!(FREE.support(SevenZip, op), Available);
        }
        assert_eq!(minimal.support(SevenZip, Volumes), Available); // host byte volumes
        assert_eq!(
            Engine {
                worker: false,
                ..FREE
            }
            .support(Zip, Create),
            NeedsComponent
        );
    }
}
