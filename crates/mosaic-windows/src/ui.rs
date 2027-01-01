//! GTK dialogs in independent processes keep the compositor, Files and Settings responsive.
use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::Command;
#[derive(Clone, Copy)]
pub struct Ui {
    pub en: bool,
}
impl Ui {
    pub fn t<'a>(self, ru: &'a str, en: &'a str) -> &'a str {
        if self.en { en } else { ru }
    }
    pub(crate) fn cmd(self, kind: &str) -> Command {
        let mut c = Command::new(option_env!("MOSAIC_WINDOWS_DIALOG").unwrap_or("zenity"));
        c.args([kind, "--title=Mosaic Windows"]);
        if matches!(kind, "--question" | "--info" | "--error") {
            c.arg("--no-markup");
        }
        c
    }
    pub fn ask(self, text: &str) -> Result<bool, String> {
        let result = self
            .cmd("--question")
            .args(["--default-cancel", "--text", text])
            .status()
            .map_err(|e| e.to_string())?;
        match result.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(format!("GTK: {result}")),
        }
    }
    pub fn show(self, text: &str, error: bool) {
        let result = self
            .cmd(if error { "--error" } else { "--info" })
            .args(["--text", text])
            .status();
        if result.is_err() {
            eprintln!("{text}");
        }
    }
    pub fn choose(
        self,
        prompt: &str,
        choices: &[(String, String)],
    ) -> Result<Option<String>, String> {
        if choices.is_empty() {
            return Ok(None);
        }
        let mut c = self.cmd("--list");
        c.args([
            "--width=570",
            "--height=400",
            "--column=ID",
            "--hide-column=1",
            "--print-column=1",
        ]);
        c.arg(format!("--column={}", self.t("Варианты", "Options")))
            .arg("--text")
            .arg(
                prompt
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;"),
            )
            .arg("--");
        for (id, label) in choices {
            c.args([id, label]);
        }
        let out = c.output().map_err(|e| e.to_string())?;
        if out.status.code() == Some(1) {
            return Ok(None);
        }
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned());
        }
        let id = String::from_utf8_lossy(&out.stdout).trim_end().to_owned();
        if id.is_empty() {
            return Ok(None);
        }
        choices
            .iter()
            .any(|(i, _)| i == &id)
            .then_some(Some(id))
            .ok_or_else(|| "Invalid selection".into())
    }
    pub fn menu(
        self,
        prompt: &str,
        items: &[(&str, &str, &str)],
    ) -> Result<Option<String>, String> {
        self.choose(
            prompt,
            &items
                .iter()
                .map(|(i, r, e)| (i.to_string(), self.t(r, e).to_owned()))
                .collect::<Vec<_>>(),
        )
    }
    pub fn file(self) -> Result<Option<PathBuf>, String> {
        let o=self.cmd("--file-selection").arg("--file-filter=Windows | *.[eE][xX][eE] *.[mM][sS][iI] *.[mM][sS][pP] *.[lL][nN][kK] *.[rR][eE][gG] *.[bB][aA][tT] *.[cC][mM][dD]").output().map_err(|e|e.to_string())?;
        if o.status.code() == Some(1) {
            return Ok(None);
        }
        if !o.status.success() {
            return Err("File chooser failed".into());
        }
        use std::os::unix::ffi::OsStrExt;
        Ok(Some(PathBuf::from(OsStr::from_bytes(
            o.stdout.strip_suffix(b"\n").unwrap_or(&o.stdout),
        ))))
    }
}
