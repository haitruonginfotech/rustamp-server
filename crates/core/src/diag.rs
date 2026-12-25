//! One shape for every error the person can see: what went wrong, why, and what to do about it.
//! `diag("Cannot take the screenshot", "Edge exited without a picture", "Update Edge, or set RUSTAMP_BROWSER")`
//! reads `Cannot take the screenshot. Cause: Edge exited without a picture. Fix: Update Edge, or set RUSTAMP_BROWSER.`

/// `problem` is a short sentence; `cause` and `fix` may be empty (that part is then left out).
pub fn diag(problem: &str, cause: &str, fix: &str) -> String {
    let end = |s: &str| s.trim().trim_end_matches('.').to_string();
    let mut out = end(problem);
    if !cause.trim().is_empty() {
        out.push_str(&format!(". Cause: {}", end(cause)));
    }
    if !fix.trim().is_empty() {
        out.push_str(&format!(". Fix: {}", end(fix)));
    }
    out.push('.');
    out
}

#[cfg(test)]
mod tests {
    use super::diag;

    #[test]
    fn has_all_three_parts() {
        assert_eq!(
            diag(
                "Cannot listen on port 443",
                "another program holds it",
                "stop it or change the port"
            ),
            "Cannot listen on port 443. Cause: another program holds it. Fix: stop it or change the port."
        );
    }

    #[test]
    fn tidies_dots_and_skips_empty_parts() {
        assert_eq!(
            diag("It failed.", "", "Try again."),
            "It failed. Fix: Try again."
        );
        assert_eq!(diag("Nothing", "", ""), "Nothing.");
    }
}
