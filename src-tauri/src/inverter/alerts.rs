//! Plain-language fault details for the inverter's `^P005FWS` reply.
//!
//! Only warning flags confirmed against the inverter's display are named; a wrong name misleads.

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct InverterAlert {
    /// "fault" or "warning".
    pub kind: &'static str,
    /// The inverter's fault code; warnings have none.
    pub code: Option<u32>,
    pub title: String,
    pub detail: String,
    pub action: String,
    /// Whether the cause is on the battery side (cells, BMS link, wiring).
    pub battery_related: bool,
    /// A notice rather than a problem: nothing needs fixing.
    pub benign: bool,
}

struct Entry {
    title: &'static str,
    detail: &'static str,
    action: &'static str,
    battery: bool,
}

const fn entry(title: &'static str, detail: &'static str, action: &'static str, battery: bool) -> Entry {
    Entry { title, detail, action, battery }
}

fn fault_entry(code: u32) -> Option<Entry> {
    Some(match code {
        1 => entry("Fan locked", "The cooling fan is stuck or blocked.", "Switch the inverter off, clear dust or obstructions and check the fan spins freely.", false),
        2 => entry("Over temperature", "The inverter's heat sink is too hot.", "Improve airflow around the inverter and reduce the load. It restarts once it cools.", false),
        3 => entry("Battery voltage too high", "The battery voltage went above the inverter's limit.", "Check the charge voltage settings and, with lithium, that the BMS is talking to the inverter.", true),
        4 => entry("Battery voltage too low", "The battery voltage fell below the inverter's limit.", "Charge the battery from the grid or solar. Check the cut-off settings and the battery cables.", true),
        5 => entry("Output short circuit or over temperature", "The output was shorted, or the converter got too hot.", "Unplug the loads, then restart. If it returns with nothing connected, call your installer.", false),
        6 => entry("Output voltage too high", "The inverter's own output voltage went too high.", "Restart the inverter. If it repeats, call your installer.", false),
        7 => entry("Overload timeout", "The load stayed above the inverter's rating for too long.", "Switch off heavy appliances, then restart the inverter.", false),
        8 => entry("Bus voltage too high", "An internal DC bus voltage went too high.", "Restart the inverter. If it repeats, call your installer.", false),
        9 => entry("Bus soft start failed", "The internal DC bus failed to start up.", "Restart the inverter. If it repeats, call your installer.", false),
        10 => entry("PV over current", "The solar input drew too much current.", "Check the panel wiring and string configuration.", false),
        11 => entry("PV over voltage", "The solar strings' voltage is above the inverter's maximum.", "Check how many panels are in series, especially on cold, bright mornings.", false),
        12 => entry("DC-DC over current", "The internal DC-DC converter drew too much current.", "Restart the inverter. If it repeats, call your installer.", false),
        13 => entry("Battery discharge over current", "The battery was drawn on harder than allowed.", "Reduce the load. Check the battery's maximum discharge current.", true),
        51 => entry("Over current", "The inverter's output current went too high.", "Switch off heavy appliances, then restart the inverter.", false),
        52 => entry("Bus voltage too low", "An internal DC bus voltage went too low.", "Restart the inverter. If it repeats, call your installer.", false),
        53 => entry("Inverter soft start failed", "The inverter stage failed to start up.", "Restart the inverter. If it repeats, call your installer.", false),
        55 => entry("Over DC voltage in AC output", "DC offset detected on the AC output.", "Restart the inverter. If it repeats, call your installer.", false),
        56 => entry("Battery connection open", "The inverter can't see the battery.", "Check the battery breaker, cables and terminals. With lithium, check the BMS is on.", true),
        57 => entry("Current sensor failed", "An internal current sensor failed.", "Restart the inverter. If it repeats, call your installer.", false),
        58 => entry("Output voltage too low", "The inverter's output voltage fell too low.", "Reduce the load and restart the inverter.", false),
        60 => entry("Power feedback protection", "Power was pushed back into the inverter.", "Check the AC wiring and any other source connected to the output.", false),
        71 => entry("Firmware version inconsistent", "The inverter's internal firmware versions don't match.", "Contact your installer or the maker for a firmware update.", false),
        72 => entry("Current sharing fault", "Parallel inverters aren't sharing current evenly.", "Check the parallel cables.", false),
        80 => entry("CAN fault", "The CAN communication link failed.", "Check the CAN cable between the inverters (or to the battery).", true),
        81 => entry("Host loss", "A parallel inverter lost its host.", "Check the parallel cables and the host inverter.", false),
        82 => entry("Synchronization loss", "Parallel inverters lost synchronization.", "Check the parallel cables.", false),
        83 => entry("Battery voltage detected differently", "Parallel inverters read different battery voltages.", "Check each inverter's battery cables are the same length and tight.", true),
        84 => entry("AC input voltage or frequency detected differently", "Parallel inverters read different grid values.", "Check the AC input wiring to every inverter.", false),
        85 => entry("AC output current unbalance", "Parallel inverters carry unequal current.", "Check the output wiring to every inverter.", false),
        86 => entry("AC output mode setting different", "Parallel inverters have different output settings.", "Make the settings match on every inverter.", false),
        _ => return None,
    })
}

/// Explains a fault code and the raised warning flags (positions in the reply, from 0).
pub fn decode(code: u32, warnings: &[usize]) -> Vec<InverterAlert> {
    let mut alerts = Vec::new();
    if code > 0 {
        let known = fault_entry(code);
        alerts.push(InverterAlert {
            kind: "fault",
            code: Some(code),
            title: known.as_ref().map_or_else(|| format!("Fault {code}"), |e| format!("Fault {code}: {}", e.title)),
            detail: known.as_ref().map_or("The inverter reported a fault code this app doesn't know.", |e| e.detail).to_string(),
            action: known.as_ref().map_or("Look the code up in the inverter's manual, or ask your installer.", |e| e.action).to_string(),
            battery_related: known.as_ref().is_some_and(|e| e.battery),
            benign: false,
        });
    }
    for &index in warnings {
        alerts.push(match index {
            // Confirmed on the inverter's display: warning 70.
            8 => InverterAlert {
                kind: "warning",
                code: Some(70),
                title: "BMS charge request (code 70)".into(),
                detail: "The inverter and the battery's BMS are communicating, and the BMS is flagging a charge request. That can happen even when the battery is nearly full (for example for cell balancing or a periodic full charge). It's a notice, not a fault.".into(),
                action: "Nothing is broken. If the battery isn't actually low, you can ignore it. If it bothers you, check the charger priority and charge current limits, and whether the inverter is allowed to charge at that time.".into(),
                battery_related: true,
                benign: true,
            },
            _ => InverterAlert {
                kind: "warning",
                code: None,
                title: format!("Warning flag #{}", index + 1),
                detail: format!(
                    "The inverter raised flag #{} in its warning list. This app doesn't know which warning that is yet, so it can't name it.",
                    index + 1
                ),
                action: "Note the warning code the inverter's display shows at the same moment, so the flag can be matched to it.".into(),
                battery_related: false,
                benign: false,
            },
        });
    }
    alerts
}

/// A short line for notifications and badges.
pub fn summary(alerts: &[InverterAlert]) -> Option<String> {
    let (first, rest) = alerts.split_first()?;
    Some(match rest.len() {
        0 => first.title.clone(),
        more => format!("{} (+{more} more)", first.title),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_known_fault_is_named_and_flagged_as_battery_side() {
        let alerts = decode(56, &[]);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].title, "Fault 56: Battery connection open");
        assert!(alerts[0].battery_related);
    }

    #[test]
    fn unknown_codes_still_get_an_entry() {
        let alerts = decode(99, &[40]);
        assert_eq!(alerts[0].title, "Fault 99");
        assert_eq!(alerts[1].title, "Warning flag #41");
        assert!(!alerts[1].benign);
    }

    #[test]
    fn flag_9_is_code_70_and_harmless() {
        let alerts = decode(0, &[8]);
        assert_eq!(alerts[0].code, Some(70));
        assert!(alerts[0].benign && alerts[0].battery_related);
    }

    #[test]
    fn nothing_raised_means_nothing_listed() {
        assert!(decode(0, &[]).is_empty());
        assert_eq!(summary(&[]), None);
    }

    #[test]
    fn the_summary_counts_the_rest() {
        assert_eq!(summary(&decode(0, &[5, 9])).as_deref(), Some("Warning flag #6 (+1 more)"));
    }
}
