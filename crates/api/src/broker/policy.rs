//! The gate in front of every model call. The order of the checks is part of the contract.

use crate::authz::Classification;

pub struct Facts {
    pub installation_enabled: bool,
    pub key_present: bool,
    pub department_enabled: bool,
    pub classification: Classification,
    pub max_classification: Classification,
    pub free_tier: bool,
    pub spent_today_usd: f64,
    pub daily_cap_usd: Option<f64>,
}

/// Why a call was refused: a short reason for the record and a sentence for people.
#[derive(Debug, PartialEq)]
pub struct Refusal {
    pub reason: &'static str,
    pub message: &'static str,
}

pub fn decide(f: &Facts) -> Result<(), Refusal> {
    let no = |reason, message| Err(Refusal { reason, message });
    if !f.installation_enabled {
        return no("ai_disabled", "AI is switched off for this installation.");
    }
    if !f.key_present {
        return no("no_key", "No Google API key is set. A platform administrator can add one in Settings.");
    }
    if !f.department_enabled {
        return no("department_ai_disabled", "AI is switched off for this department.");
    }
    if f.classification > f.max_classification {
        return no("classification", "This item's classification is above what this department allows to be sent to AI.");
    }
    if f.free_tier && f.classification > Classification::Public {
        return no("free_tier", "The Google key is on the free tier, whose content Google may use. Only public items can be sent.");
    }
    if f.daily_cap_usd.is_some_and(|cap| f.spent_today_usd >= cap) {
        return no("cost_cap", "This department has reached its AI cost limit for today.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_failing_check_decides() {
        let mut f = Facts {
            installation_enabled: false,
            key_present: false,
            department_enabled: false,
            classification: Classification::Restricted,
            max_classification: Classification::Internal,
            free_tier: true,
            spent_today_usd: 5.0,
            daily_cap_usd: Some(5.0),
        };
        let reason = |f: &Facts| decide(f).err().map(|r| r.reason);
        assert_eq!(reason(&f), Some("ai_disabled"));
        f.installation_enabled = true;
        assert_eq!(reason(&f), Some("no_key"));
        f.key_present = true;
        assert_eq!(reason(&f), Some("department_ai_disabled"));
        f.department_enabled = true;
        assert_eq!(reason(&f), Some("classification"));
        f.classification = Classification::Internal;
        assert_eq!(reason(&f), Some("free_tier"));
        f.classification = Classification::Public;
        assert_eq!(reason(&f), Some("cost_cap"));
        f.daily_cap_usd = Some(5.01);
        assert_eq!(reason(&f), None);
        f.free_tier = false;
        f.classification = Classification::Internal;
        assert_eq!(reason(&f), None);
    }
}
