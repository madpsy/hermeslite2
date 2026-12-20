use std::fmt;

/// What went wrong, in a form a user can be shown (`Display` gives plain words).
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// The address could not be used.
    BadAddress(String),
    /// Nothing answered there, or the name was not found (the text says which).
    Unreachable(String),
    /// Something answered, but not as a kiwi-offload kbridge does.
    NotKbridge(String),
    /// Another host holds the box's host port (kbridge serves one at a time and closes a second at once): who, as
    /// its info names it (its label and address; empty when unknown).
    InUse(String),
    /// kbridge closed the connection, or it broke: why, as far as it can be told.
    Closed(String),
    /// Attached, but no data arrived (UDP: something on the way drops the datagrams).
    NoData(String),
    /// A slice that is not this host's: the box's standing slices, and ids out of range, are never touched.
    NotOurs(u32),
    /// The connection is gone or was never made.
    NotAttached,
    /// kweb (the box's web receiver) has the most listeners it takes (`max_users`, the number): its page waits and
    /// tries again.
    Full(u32),
    /// Something answered on the web port, but not as kweb's WebSocket does.
    NotKweb(String),
    /// kweb closed the connection before taking it (it has the most connections it keeps open at once).
    Refused(String),
    /// An argument that cannot be sent (not a number, out of range): why.
    Invalid(String),
    /// Something this client will not ask kweb for (it would change the box for other listeners): why.
    NotAllowed(String),
}

impl std::error::Error for Error {}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::BadAddress(m) => f.write_str(m),
            Error::Unreachable(m) => f.write_str(m),
            Error::NotKbridge(m) if m.is_empty() => f.write_str("not a KiwiSDR (Offload)"),
            Error::NotKbridge(m) => write!(f, "not a KiwiSDR (Offload): {m}"),
            Error::InUse(who) if who.is_empty() => f.write_str("in use by another host"),
            Error::InUse(who) => write!(f, "in use by another host: {who}"),
            Error::Closed(m) if m.is_empty() => f.write_str("the KiwiSDR (Offload) closed the connection"),
            Error::Closed(m) => write!(f, "the KiwiSDR (Offload) closed the connection ({m})"),
            Error::NoData(m) => f.write_str(m),
            Error::NotOurs(s) => write!(f, "slice {s} is not this receiver's to change"),
            Error::NotAttached => f.write_str("not connected"),
            Error::Full(n) => {
                write!(f, "the KiwiSDR (Offload)'s web receiver is full ({n} listeners): try again later")
            }
            Error::NotKweb(m) if m.is_empty() => f.write_str("not a KiwiSDR (Offload)'s web receiver"),
            Error::NotKweb(m) => write!(f, "not a KiwiSDR (Offload)'s web receiver: {m}"),
            Error::Refused(m) if m.is_empty() => {
                f.write_str("the KiwiSDR (Offload)'s web receiver refused the connection")
            }
            Error::Refused(m) => write!(f, "the KiwiSDR (Offload)'s web receiver refused the connection ({m})"),
            Error::Invalid(m) => f.write_str(m),
            Error::NotAllowed(m) => f.write_str(m),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_plain_words() {
        assert_eq!(Error::InUse(String::new()).to_string(), "in use by another host");
        assert_eq!(
            Error::InUse("HPSDR bridge (10.0.0.2:4000)".into()).to_string(),
            "in use by another host: HPSDR bridge (10.0.0.2:4000)"
        );
        assert_eq!(Error::NotKbridge(String::new()).to_string(), "not a KiwiSDR (Offload)");
        assert_eq!(Error::Closed(String::new()).to_string(), "the KiwiSDR (Offload) closed the connection");
        assert_eq!(
            Error::Closed("no data for 5 s".into()).to_string(),
            "the KiwiSDR (Offload) closed the connection (no data for 5 s)"
        );
        assert_eq!(Error::NotOurs(0).to_string(), "slice 0 is not this receiver's to change");
        assert_eq!(
            Error::Full(10).to_string(),
            "the KiwiSDR (Offload)'s web receiver is full (10 listeners): try again later"
        );
        assert_eq!(Error::NotKweb(String::new()).to_string(), "not a KiwiSDR (Offload)'s web receiver");
        assert_eq!(Error::NotKweb("HTTP 404".into()).to_string(), "not a KiwiSDR (Offload)'s web receiver: HTTP 404");
        assert_eq!(
            Error::Refused(String::new()).to_string(),
            "the KiwiSDR (Offload)'s web receiver refused the connection"
        );
    }
}
