use std::fmt;

/// What went wrong, in a form a user can be shown (`Display` gives plain words, and what to do where there is
/// something).
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// No SDRplay API installed (or the library found is not it): where it was looked for, and where to get one.
    NoApi(String),
    /// The API's service did not answer: why, and how to start it on this OS.
    NoService(String),
    /// The API is older than 3.15 (its version).
    WrongVersion(f32),
    /// The API's library and its service are different versions (the library's path).
    VersionMismatch(String),
    /// No such RSP (or tuner): what the API lists instead.
    NotFound(String),
    /// Another program (or another stream here) has it: which, as far as can be told.
    InUse(String),
    /// Settings this RSP cannot take (an antenna it has not, a tuner 2 on a one-tuner model, a window too wide for
    /// dual-tuner mode): trying again will not help.
    Refused(String),
    /// An API call failed: its number and what it was for, with the API's words.
    Api(i32, String),
    /// The RSP went (unplugged, or the service stopped).
    Removed,
    /// It started but sent nothing (seconds).
    NoSamples(f64),
}

impl std::error::Error for Error {}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NoApi(m) => f.write_str(m),
            Error::NoService(m) => f.write_str(m),
            Error::WrongVersion(v) => write!(
                f,
                "the SDRplay API installed is {v:.2}: 3.15 or newer is needed (SDRplay's API, sdrplay.com/api, or \
                 OpenRSP, openrsp.dev)"
            ),
            Error::VersionMismatch(where_) => write!(
                f,
                "the SDRplay API's library ({where_}) and its service are different versions: install the API \
                 again, so both are one version"
            ),
            Error::NotFound(m) => f.write_str(m),
            Error::InUse(m) => f.write_str(m),
            Error::Refused(m) => f.write_str(m),
            Error::Api(_, m) => f.write_str(m),
            Error::Removed => f.write_str("the RSP went (unplugged, or the SDRplay API's service stopped)"),
            Error::NoSamples(s) => write!(f, "the RSP started but sent nothing for {s:.0} s"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_plain_words() {
        assert_eq!(
            Error::WrongVersion(3.13).to_string(),
            "the SDRplay API installed is 3.13: 3.15 or newer is needed (SDRplay's API, sdrplay.com/api, or OpenRSP, \
             openrsp.dev)"
        );
        assert!(Error::VersionMismatch("/usr/local/lib/libsdrplay_api.so.3".into()).to_string().contains("install"));
        assert_eq!(Error::Removed.to_string(), "the RSP went (unplugged, or the SDRplay API's service stopped)");
        assert_eq!(Error::NoSamples(10.0).to_string(), "the RSP started but sent nothing for 10 s");
        assert_eq!(Error::InUse("in use".into()).to_string(), "in use");
        assert_eq!(
            Error::Api(1, "the RSP would not start: sdrplay_api_Fail (1)".into()).to_string(),
            "the RSP would not start: sdrplay_api_Fail (1)"
        );
    }
}
