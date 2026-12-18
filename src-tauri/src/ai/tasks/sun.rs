use crate::automation::agent::{AgentError, SunInfo, SunInput};

pub fn run(input: &SunInput) -> Result<SunInfo, AgentError> {
    crate::automation::sun::sun_info_now(input.latitude, input.longitude)
        .ok_or_else(|| AgentError::ScriptFailed("the sun doesn't rise or set at this location today".into()))
}
