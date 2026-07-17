/// Values available for substitution into a user-configured trigger command
/// template via `{class}`, `{confidence}`, `{timestamp}`, `{source}`.
pub struct TriggerContext<'a> {
    pub class: &'a str,
    pub confidence: f32,
    pub timestamp_ms: u64,
    pub source: &'a str,
}

pub fn format_command(template: &str, ctx: &TriggerContext) -> String {
    template
        .replace("{class}", ctx.class)
        .replace("{confidence}", &format!("{:.2}", ctx.confidence))
        .replace("{timestamp}", &ctx.timestamp_ms.to_string())
        .replace("{source}", ctx.source)
}

/// Fire-and-forget execution of the (already-templated) shell command. The
/// child process is spawned but not waited on, so a slow/hanging command
/// never blocks the detection pipeline.
pub fn execute(command: &str) -> std::io::Result<()> {
    if command.trim().is_empty() {
        return Ok(());
    }

    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("cmd")
            .args(["/C", command])
            .spawn()?;
    }
    #[cfg(not(target_os = "windows"))]
    {
        std::process::Command::new("sh")
            .args(["-c", command])
            .spawn()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substitutes_all_placeholders() {
        let ctx = TriggerContext {
            class: "deer",
            confidence: 0.873,
            timestamp_ms: 1_752_400_000_000,
            source: "rtsp",
        };

        let result = format_command(
            "notify.exe --class={class} --confidence={confidence} --at={timestamp} --src={source}",
            &ctx,
        );

        assert_eq!(
            result,
            "notify.exe --class=deer --confidence=0.87 --at=1752400000000 --src=rtsp"
        );
    }

    #[test]
    fn leaves_template_unchanged_when_no_placeholders_present() {
        let ctx = TriggerContext {
            class: "deer",
            confidence: 0.5,
            timestamp_ms: 0,
            source: "test",
        };

        let result = format_command("echo hello", &ctx);

        assert_eq!(result, "echo hello");
    }

    #[test]
    fn repeated_placeholders_all_substitute() {
        let ctx = TriggerContext {
            class: "deer",
            confidence: 1.0,
            timestamp_ms: 42,
            source: "test",
        };

        let result = format_command("{class}-{class}", &ctx);

        assert_eq!(result, "deer-deer");
    }

    #[test]
    fn execute_is_a_noop_for_blank_command() {
        assert!(execute("   ").is_ok());
        assert!(execute("").is_ok());
    }
}
