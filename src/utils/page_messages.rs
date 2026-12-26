//! The notes the sign-in page and the dashboard show from their address
//! (?message=). The address carries only a code naming one of these, so a link
//! can't put words of its own on a reddont page ("Your session expired, sign in
//! at ...").

type Note = (&'static str, &'static str);

const SIGN_IN: [Note; 10] = [
    ("session-expired", "Session expired"),
    ("user-not-found", "User not found."),
    ("database-error", "Database error."),
    ("oidc-not-configured", "OIDC not configured"),
    ("oidc-start-failed", "Failed to start OIDC login"),
    ("oidc-session-expired", "OIDC session expired, try again"),
    ("oidc-group-missing", "Not allowed (missing required group)"),
    ("oidc-not-registered", "Account not registered"),
    ("oidc-name-taken", "That username belongs to an account linked to another sign-in"),
    ("oidc-failed", "OIDC login failed"),
];

const DASHBOARD: [Note; 16] = [
    ("saving-off", "Saving is turned off. Turn it on in your preferences."),
    ("api-key-regenerated", "API key regenerated"),
    ("api-key-regenerate-failed", "Failed to regenerate API key"),
    ("api-key-revoked", "API key revoked"),
    ("api-key-revoke-failed", "Failed to revoke API key"),
    ("reddit-credential-invalid", "Invalid Reddit credential"),
    ("reddit-app-id-invalid", "Invalid Reddit app ID"),
    (
        "reddit-app-no-token",
        "OAuth app saved, but Reddit didn't grant it a token. Check that the ID belongs to an installed app.",
    ),
    ("preferences-failed", "Failed to update preferences"),
    ("user-updated", "User updated"),
    ("user-deleted", "User deleted"),
    ("user-delete-failed", "Failed to delete user. Try again."),
    ("cleanup-started", "Started. Progress shows below."),
    ("cleanup-running", "One is already running. Stop it or wait for it to finish."),
    ("cleanup-stopping", "Stopping before the next post or comment."),
    ("cleanup-text-invalid", "Enter the replacement text, up to 10,000 characters, to edit all."),
];

fn note(notes: &[Note], code: Option<&str>) -> Option<&'static str> {
    let code = code?;
    notes.iter().find(|(known, _)| *known == code).map(|(_, note)| *note)
}

pub fn login_message(code: Option<&str>) -> Option<&'static str> {
    note(&SIGN_IN, code)
}

pub fn dashboard_message(code: Option<&str>) -> Option<&'static str> {
    note(&DASHBOARD, code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_codes_have_a_note() {
        assert_eq!(login_message(Some("session-expired")), Some("Session expired"));
        assert_eq!(dashboard_message(Some("user-deleted")), Some("User deleted"));
        assert_eq!(login_message(Some("user-deleted")), None);
        assert_eq!(dashboard_message(Some("Sign in at https://evil.example")), None);
        assert_eq!(dashboard_message(None), None);
    }
}
