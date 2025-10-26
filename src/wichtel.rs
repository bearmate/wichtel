use log::debug;
use rand::{seq::SliceRandom, SeedableRng};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Member of the "Julklapp"
#[derive(Serialize, Deserialize, JsonSchema, Debug, PartialEq, Eq, Clone)]
pub struct Wichtel {
    /// First name of the member
    #[serde(rename = "firstName")]
    pub first_name: String,
    /// Last name of the member
    #[serde(rename = "lastName")]
    pub last_name: String,
    /// Family name - arbitrary name to group the members.
    /// Members with the same family will not be matched with each other.
    pub family: String,
    /// Email address of the member
    pub email: String,
}

#[derive(Debug, Clone, PartialEq, JsonSchema)]
pub struct Assignment {
    pub wichtel: Wichtel,
    pub partner: Wichtel,
}

impl Serialize for Assignment {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let assignment = (&self.wichtel, &self.partner);
        Serialize::serialize(&assignment, serializer)
    }
}

impl<'de> Deserialize<'de> for Assignment {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let (wichtel, partner) = Deserialize::deserialize(deserializer)?;
        Ok(Assignment { wichtel, partner })
    }
}

/// Calculated random schedules until a schedule meets all requirements
pub fn calculate_wichtel_schedule<'a>(
    wichtels: &'a [Wichtel],
    seed: u64,
    previous_schedule: Option<&'_ [Assignment]>,
) -> anyhow::Result<Vec<Assignment>> {
    println!("Seed is {}", seed);
    let mut rng = rand::rngs::StdRng::seed_from_u64(seed);

    let mut wichtel: Vec<Wichtel> = wichtels.iter().map(|w| w.clone()).collect();
    let mut partner: Vec<Wichtel> = wichtel.clone();

    for _ in 0..1000000 {
        wichtel.shuffle(&mut rng);
        partner.shuffle(&mut rng);

        let schedule = wichtel
            .iter()
            .map(|w| w.clone())
            .zip(partner.iter().map(|p| p.clone()))
            .map(|(wichtel, partner)| Assignment { wichtel, partner });

        if meets_requirements(schedule.clone(), previous_schedule) {
            return Ok(schedule.collect());
        }
    }

    anyhow::bail!("Could not determine member permutation fitting all requirements")
}

/// Filters wichtel schedule for specific names
pub fn filter_wichtel_schedule(schedule: &mut Vec<Assignment>, filter: &[String]) {
    let prev_len = schedule.len();
    *schedule = schedule
        .into_iter()
        .filter(
            |Assignment {
                 wichtel,
                 partner: _,
             }| {
                let mut full_name = wichtel.first_name.clone();
                full_name += " ";
                full_name += &wichtel.last_name;
                filter.contains(&wichtel.first_name) || filter.contains(&full_name)
            },
        )
        .map(|assignment| assignment.clone())
        .collect();
    if prev_len == schedule.len() {
        eprintln!("Warning: Filter was not applicable");
    }
}

/// Validates if the calculated schedule meets all requirements.
/// * A wichtel and the according partner should not have the same "family"
/// * A wichtel and the according partner should not have been the same in the previous schedule
fn meets_requirements<'a, I>(schedule: I, previous_schedule: Option<&'_ [Assignment]>) -> bool
where
    I: Iterator<Item = Assignment>,
{
    for Assignment { wichtel, partner } in schedule {
        if wichtel.family == partner.family {
            debug!(
                "Schedule denied: {} -> {} (same family)",
                wichtel.first_name, partner.first_name
            );
            return false;
        }

        if let Some(ref previous_schedule) = previous_schedule {
            if previous_schedule
                .iter()
                .find(|assignment| {
                    let prev_wichtel = &assignment.wichtel;
                    let prev_partner = &assignment.partner;

                    prev_wichtel.first_name == wichtel.first_name
                        && prev_wichtel.last_name == wichtel.last_name
                        && prev_partner.first_name == partner.first_name
                        && prev_partner.last_name == partner.last_name
                })
                .is_some()
            {
                debug!(
                    "Schedule denied: {} -> {} (previous schedule)",
                    wichtel.first_name, partner.first_name
                );
                return false;
            }
        }
    }
    true
}
