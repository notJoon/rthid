//! Final exports and pending saves after input stops.

use super::App;
use crate::{export, store};
use rthid_io::io::{Done, IO, Op, Outcome};
use std::{
    io,
    path::Path,
    time::{Duration, Instant},
};

impl App {
    /// Drains pending work and returns the first completion, save or export error.
    pub fn shutdown(
        &mut self,
        mut io: IO,
        config: Option<&Path>,
        mut timing: impl FnMut(Op, Duration, &Path) -> io::Result<()>,
    ) -> io::Result<()> {
        self.finish();
        for (job, tag) in self.take_jobs() {
            io.submit(job, tag);
        }
        let mut result = Ok(());
        for done in io.finish() {
            result = result.and(timing(done.op(), done.elapsed, done.path()));
            result = result.and(complete_on_quit(self, done));
        }
        result
            .and(save_on_quit(config, &self.library.unsaved(), &mut timing))
            .and(self.export_result())
    }
}

fn complete_on_quit(app: &mut App, done: Done) -> io::Result<()> {
    let result = match &done.outcome {
        Outcome::Saved(Err(error)) => Err(io::Error::other(error.to_string())),
        Outcome::Exported(Err(error)) if done.tag != export::COMPANION_TAG => Err(
            io::Error::other(format!("export: {}: {}", error.cause, error.path.display())),
        ),
        Outcome::Exported(_) | Outcome::Updated(_) | Outcome::Saved(_) => Ok(()),
        _ => return Ok(()),
    };
    app.complete(done);
    result
}

fn save_on_quit(
    path: Option<&Path>,
    pending: &[store::Change],
    timing: &mut impl FnMut(Op, Duration, &Path) -> io::Result<()>,
) -> io::Result<()> {
    if !pending.is_empty()
        && let Some(path) = path
    {
        let started = Instant::now();
        let result = store::save(path, Duration::from_secs(1), pending);
        timing(Op::Save, started.elapsed(), path)?;
        result?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings;
    #[test]
    fn quit_reports_an_unfinished_interactive_export() {
        use rthid_io::io::{Cause, IoError, Op};
        let mut app = App::builtin(image::RgbaImage::new(1, 1), None);
        let error = IoError {
            op: Op::Encode,
            path: "plates.zip".into(),
            cause: Cause::TimedOut,
        };
        let done = Done::new(1, Duration::ZERO, Outcome::Exported(Err(error)));
        let error = complete_on_quit(&mut app, done).unwrap_err().to_string();
        assert!(
            error.contains("plates.zip") && error.contains("did not finish"),
            "{error}"
        );
    }

    #[test]
    fn quit_retries_pending_changes_and_returns_save_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let changes = vec![store::Change::UpsertTemplate(settings::Template::capture(
            "Pending".into(),
            &settings::Settings::default(),
        ))];
        std::fs::write(&path, "version = [").unwrap();
        assert!(store::save(&path, Duration::from_millis(50), &changes).is_err());
        assert!(save_on_quit(Some(&path), &changes, &mut |_, _, _| Ok(())).is_err());
        std::fs::write(&path, "version = 1").unwrap();
        save_on_quit(Some(&path), &changes, &mut |_, _, _| Ok(())).unwrap();
        assert!(
            store::load(&path)
                .templates
                .iter()
                .any(|t| t.name == "Pending")
        );
    }
}
