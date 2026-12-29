//! The model describes a body. This optional section describes its wild population.
use super::{Controller, Deserialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Habitat {
    #[default]
    Land,
    Grass,
    Sand,
    Snow,
    Air,
    Water,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Diet {
    #[default]
    Forage,
    Plants,
    Prey,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Den {
    #[default]
    None,
    Nest,
    Burrow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Wildlife {
    pub habitat: Habitat,
    pub group: usize,
    pub diet: Diet,
    pub den: Den,
    pub breed: bool,
}
impl Default for Wildlife {
    fn default() -> Self {
        Self {
            habitat: Habitat::Land,
            group: 4,
            diet: Diet::Forage,
            den: Den::None,
            breed: false,
        }
    }
}
impl Wildlife {
    pub(super) fn validate(self, controller: Controller) -> Result<(), String> {
        if !(1..=8).contains(&self.group) {
            return Err("wildlife group must have 1 to 8 founders".into());
        }
        let expected = match self.habitat {
            Habitat::Air => Controller::Fly,
            Habitat::Water => Controller::Swim,
            _ => Controller::Walk,
        };
        if controller != expected {
            return Err(format!(
                "{:?} habitat needs a {expected:?} controller",
                self.habitat
            ));
        }
        if controller != Controller::Walk
            && (self.diet != Diet::Forage || self.den != Den::None || self.breed)
        {
            return Err("custom diets, dens and breeding require a walking controller".into());
        }
        if self.breed && self.group < 2 {
            return Err("breeding requires at least two founders".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    #[test]
    fn wildlife_is_optional_and_validated_against_body() {
        assert!(Blueprint::parse(BEETLE).unwrap().wildlife().is_none());
        for (text, spec, ok) in [
            (
                BEETLE,
                r#"{"group":4,"habitat":"grass","den":"nest","breed":true,"diet":"plants"}"#,
                true,
            ),
            (BEETLE, r#"{"breed":true,"group":1}"#, false),
            (BEETLE, r#"{"group":0}"#, false),
            (BEETLE, r#"{"group":9}"#, false),
            (BEETLE, r#"{"group":3,"script":""}"#, false),
            (ADDER, r#"{"habitat":"sand","group":3,"diet":"prey"}"#, true),
            (ADDER, r#"{"den":"burrow"}"#, false),
            (ADDER, r#"{"den":"nest"}"#, false),
            (KINGFISHER, r#"{"habitat":"air","group":8}"#, true),
            (KINGFISHER, r#"{"habitat":"water"}"#, false),
            (TROUT, r#"{"habitat":"water","den":"nest"}"#, false),
            (TROUT, r#"{"habitat":"water"}"#, true),
        ] {
            let value = text.replacen('{', &format!(r#"{{"wildlife":{spec},"#), 1);
            assert_eq!(Blueprint::parse(&value).is_ok(), ok, "{spec}");
        }
    }
}
