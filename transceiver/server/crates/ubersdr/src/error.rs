use std::fmt;

/// What went wrong, in a form a user can be shown (`Display` gives plain words).
#[derive(Debug)]
pub enum Error {
    /// The receiver could not be reached, or the address could not be used (the text says which).
    Http(String),
    /// Something answered, but not as UberSDR does.
    NotUberSdr(String),
    /// The receiver said no: the HTTP status (or the status in its error message, 0 when it gave none) and its
    /// reason, as it worded it.
    Refused { status: u16, reason: String },
    /// The password was wrong.
    BadPassword,
    /// The audio socket closed. UberSDR closes without a word when a session is kicked or runs out of time, so the
    /// reason is often empty.
    Closed(String),
    /// The receiver sent something that could not be read.
    Protocol(String),
}

impl std::error::Error for Error {}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Http(m) => f.write_str(m),
            Error::NotUberSdr(m) if m.is_empty() => f.write_str("not an UberSDR receiver"),
            Error::NotUberSdr(m) => write!(f, "not an UberSDR receiver ({m})"),
            Error::Refused { status, reason } => f.write_str(&refusal_words(*status, reason)),
            Error::BadPassword => f.write_str("password rejected"),
            Error::Closed(r) if r.is_empty() => f.write_str("the receiver closed the connection"),
            Error::Closed(r) => write!(f, "the receiver closed the connection ({r})"),
            Error::Protocol(m) => write!(f, "unexpected data from the receiver: {m}"),
        }
    }
}

/// The server's reasons are written for its own web page ("Please refresh the page"), so the known ones are put
/// in words that fit a native receiver; anything else is passed on as it came.
fn refusal_words(status: u16, reason: &str) -> String {
    let r = reason.trim();
    // "Maximum unique users reached (20 of 20)"
    if let Some(rest) = r.strip_prefix("Maximum unique users reached") {
        return match bracketed(rest) {
            Some(n) => format!("the receiver is full ({n} users)"),
            None => "the receiver is full".into(),
        };
    }
    // "Maximum unique users per IP reached (2)"
    if let Some(rest) = r.strip_prefix("Maximum unique users per IP reached") {
        return match bracketed(rest) {
            Some(n) => format!("too many users from your address (the limit is {n})"),
            None => "too many users from your address".into(),
        };
    }
    // "Daily time limit reached (60 minutes per 24 hours). Please try again later."
    if let Some(rest) = r.strip_prefix("Daily time limit reached") {
        return match bracketed(rest) {
            Some(n) => format!("your daily time on this receiver is used up ({n}); try again later"),
            None => "your daily time on this receiver is used up; try again later".into(),
        };
    }
    if r.starts_with("This receiver requires a password") {
        return "this receiver needs a password".into();
    }
    if r.starts_with("Rate limit exceeded. Please wait") || r.starts_with("Too Many Requests") {
        return "too many connection attempts; wait a minute and try again".into();
    }
    if r.starts_with("Rate limit exceeded") {
        return "commands sent too fast; the receiver ignored one".into();
    }
    if r.starts_with("Your IP address has been banned") || r == "Unauthorized" {
        return "this receiver has banned your address".into();
    }
    if r.starts_with("Your browser or client has been banned") {
        return "this receiver does not accept this program".into();
    }
    if r.starts_with("Your session has been terminated") {
        return "the receiver's operator ended your session".into();
    }
    if r.starts_with("Invalid session") || r.starts_with("Session IP mismatch") {
        return "the receiver no longer knows this session; connect again".into();
    }
    if r.is_empty() {
        return match status {
            0 => "the receiver refused".into(),
            s => format!("the receiver refused (HTTP {s})"),
        };
    }
    format!("the receiver refused: {r}")
}

/// The text inside the first pair of brackets.
fn bracketed(s: &str) -> Option<&str> {
    let open = s.find('(')?;
    let close = s[open..].find(')')? + open;
    Some(&s[open + 1..close])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(status: u16, reason: &str) -> String {
        Error::Refused {
            status,
            reason: reason.into(),
        }
        .to_string()
    }

    #[test]
    fn refusals_in_plain_words() {
        assert_eq!(
            refused(503, "Maximum unique users reached (20 of 20)"),
            "the receiver is full (20 of 20 users)"
        );
        assert_eq!(
            refused(503, "Maximum unique users per IP reached (2)"),
            "too many users from your address (the limit is 2)"
        );
        assert_eq!(
            refused(
                429,
                "Daily time limit reached (60 minutes per 24 hours). Please try again later."
            ),
            "your daily time on this receiver is used up (60 minutes per 24 hours); try again later"
        );
        assert_eq!(
            refused(403, "This receiver requires a password to access"),
            "this receiver needs a password"
        );
        assert_eq!(
            refused(429, "Rate limit exceeded. Please wait before trying again."),
            "too many connection attempts; wait a minute and try again"
        );
        assert_eq!(
            refused(429, "Too Many Requests - Connection rate limit exceeded"),
            "too many connection attempts; wait a minute and try again"
        );
        assert_eq!(
            refused(429, "Rate limit exceeded. Please slow down."),
            "commands sent too fast; the receiver ignored one"
        );
        assert_eq!(
            refused(403, "Your IP address has been banned"),
            "this receiver has banned your address"
        );
        assert_eq!(refused(401, "Unauthorized"), "this receiver has banned your address");
        assert_eq!(
            refused(403, "Your browser or client has been banned"),
            "this receiver does not accept this program"
        );
        assert_eq!(
            refused(410, "Your session has been terminated. Please refresh the page."),
            "the receiver's operator ended your session"
        );
        assert_eq!(
            refused(0, "Invalid session. Please refresh the page and try again."),
            "the receiver no longer knows this session; connect again"
        );
        assert_eq!(
            refused(0, "Invalid mode 'xyz'"),
            "the receiver refused: Invalid mode 'xyz'"
        );
        assert_eq!(refused(0, ""), "the receiver refused");
        assert_eq!(refused(502, " "), "the receiver refused (HTTP 502)");
        assert_eq!(refused(503, "Maximum unique users reached"), "the receiver is full");
    }

    #[test]
    fn other_errors_in_plain_words() {
        assert_eq!(Error::BadPassword.to_string(), "password rejected");
        assert_eq!(
            Error::Closed(String::new()).to_string(),
            "the receiver closed the connection"
        );
        assert_eq!(
            Error::Closed("going away".into()).to_string(),
            "the receiver closed the connection (going away)"
        );
        assert_eq!(Error::NotUberSdr(String::new()).to_string(), "not an UberSDR receiver");
        assert_eq!(
            Error::NotUberSdr("http://a/ answered HTTP 404".into()).to_string(),
            "not an UberSDR receiver (http://a/ answered HTTP 404)"
        );
        assert_eq!(
            Error::Http("no address entered".into()).to_string(),
            "no address entered"
        );
        assert_eq!(
            Error::Protocol("bad magic".into()).to_string(),
            "unexpected data from the receiver: bad magic"
        );
    }
}
