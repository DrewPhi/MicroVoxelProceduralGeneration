//! Local, deterministic editing of a bounded creature definition. Every
//! accepted command is reflected in the exported JSON and revalidated by
//! the same Blueprint parser that the game uses when launching.
use super::Import;
use crate::Result;
use frontier_creatures::blueprint::{ADDER, BEETLE, KINGFISHER, NEWT, TROUT};
use serde_json::{json, Value};

fn template(word: &str) -> Option<&'static str> {
    Some(match word {
        "beetle" | "beetles" => BEETLE,
        "newt" | "newts" => NEWT,
        "snake" | "snakes" | "adder" | "adders" => ADDER,
        "bird" | "birds" | "kingfisher" | "kingfishers" => KINGFISHER,
        "fish" | "trout" => TROUT,
        _ => return None,
    })
}

fn color(word: &str) -> Option<&str> {
    Some(match word {
        "red" => "#ed453d",
        "orange" => "#fc8126",
        "gold" | "yellow" => "#ffcf38",
        "green" => "#50bc4f",
        "teal" => "#29bbbc",
        "blue" => "#3776e2",
        "purple" | "violet" => "#9b59ed",
        "pink" => "#f469a6",
        "white" => "#f6f6f0",
        "black" => "#272735",
        "brown" => "#a7673a",
        _ if word.len() == 7
            && word.starts_with('#')
            && word[1..].bytes().all(|c| c.is_ascii_hexdigit()) =>
        {
            word
        }
        _ => return None,
    })
}

fn recolor(model: &mut Value, hex: &str, selected: Option<&str>) -> Result<()> {
    let palette = model["palette"].as_object_mut().ok_or("No palette")?;
    if let Some(name) = selected {
        let pigment = palette
            .get_mut(name)
            .ok_or_else(|| format!("No paint named {name}"))?;
        *pigment = json!([hex, hex]);
        return Ok(());
    }
    let dye = u32::from_str_radix(&hex[1..], 16)?;
    for (name, shades) in palette {
        if matches!(
            name.as_str(),
            "eye" | "ink" | "bill" | "foot" | "legs" | "belly"
        ) {
            continue;
        }
        // Keep the distinction between light and dark markings and
        // between individuals at opposite ends of the pigment range.
        for shade in shades.as_array_mut().ok_or("Expected a pair of colors")? {
            let rgb = u32::from_str_radix(&shade.as_str().ok_or("Expected a color")?[1..], 16)?;
            let strength = 95 + 160 * ((rgb >> 16) + ((rgb >> 8) & 255) + (rgb & 255)) / (3 * 255);
            let tinted = [16, 8, 0].into_iter().fold(0u32, |out, shift| {
                let channel =
                    (((dye >> shift) & 255) * strength * 4 / 255 + ((rgb >> shift) & 255)) / 5;
                out | (channel << shift)
            });
            *shade = json!(format!("#{tinted:06x}"));
        }
    }
    Ok(())
}

// Re-space a mirrored leg pattern along the existing support polygon.
// Named templates with prescribed anatomy must keep their original legs.
fn pairs(model: &mut Value, count: u8) -> Result<()> {
    if !(2..=12).contains(&count)
        || count % 2 != 0
        || !model["controller"].is_null() && model["controller"] != "walk"
    {
        return Err("Use 2, 4, 6, 8, 10 or 12 legs on a walker.".into());
    }
    let legs = model["legs"].as_array_mut().ok_or("No legs")?;
    if legs.len() < 2 || !legs.iter().all(|l| l["pair"] == true) {
        return Err("Reshaping needs at least two mirrored leg pairs.".into());
    }
    let old = std::mem::take(legs);
    let n = usize::from(count / 2);
    for i in 0..n {
        let t = if n == 1 {
            0.5
        } else {
            i as f64 / (n - 1) as f64
        };
        let p = t * (old.len() - 1) as f64;
        let mut leg = old[p.round() as usize].clone();
        for part in ["socket", "foot"] {
            let a = old[p.floor() as usize][part][0]
                .as_f64()
                .ok_or("Missing leg coordinate")?;
            let b = old[p.ceil() as usize][part][0]
                .as_f64()
                .ok_or("Missing leg coordinate")?;
            leg[part][0] = json!(a + p.fract() * (b - a));
        }
        leg["group"] = json!(i % 2);
        legs.push(leg);
    }
    Ok(())
}

pub(super) fn apply(prompt: &str, current: Option<&Import>) -> Result<Import> {
    if prompt.len() > 512 {
        return Err("Use 512 bytes or fewer per edit.".into());
    }
    let words: Vec<_> = prompt
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '=' | ';'))
        .filter(|s| !s.is_empty())
        .collect();
    let mut tokens: Vec<_> = words.iter().map(|s| s.to_ascii_lowercase()).collect();
    let name = tokens
        .iter()
        .position(|s| matches!(s.as_str(), "name" | "named" | "called"))
        .map(|i| {
            tokens.truncate(i);
            words[i + 1..].join(" ")
        });
    let mut bases = tokens.iter().filter_map(|s| template(s));
    let base = bases.next();
    if bases.next().is_some() {
        return Err("Choose a single creature type.".into());
    }
    let source = base
        .or_else(|| current.map(|m| m.source.as_str()))
        .ok_or("Start with beetle, newt, adder, kingfisher or trout, or drop your JSON file.")?;
    let mut model: Value = serde_json::from_str(source)?;
    let mut changed = name.is_some();
    if let Some(n) = name {
        model["name"] = json!(n);
    }
    let mut wild = model.get("wildlife").cloned().unwrap_or(Value::Null);
    let habitat = match model["controller"].as_str() {
        Some("fly") => "air",
        Some("swim") => "water",
        _ => "land",
    };
    let mut cursor = tokens.iter().map(String::as_str).peekable();
    while let Some(word) = cursor.next() {
        if template(word).is_some() {
            continue;
        }
        match word {
            "a" | "an" | "the" | "to" | "in" | "of" | "and" | "it" | "with" | "that" | "make"
            | "create" | "my" | "me" | "give" | "turn" | "into" => continue,
            "solo" | "alone" => wild = Value::Null,
            "wild" | "expedition" => {
                if wild.is_null() {
                    wild = json!({"habitat":habitat})
                }
            }
            "herd" | "group" | "flock" | "school" | "pack" => {
                cursor.next_if_eq(&"of");
                let n = cursor
                    .next()
                    .ok_or("Give a group size from 1 to 8.")?
                    .parse::<u8>()?;
                wild["group"] = json!(n);
            }
            "grass" | "grassland" | "meadow" => wild["habitat"] = json!("grass"),
            "sand" | "snow" | "land" | "air" | "water" => wild["habitat"] = json!(word),
            "graze" | "grazes" | "grazing" | "grazer" | "herbivore" | "plants" => {
                wild["diet"] = json!("plants")
            }
            "hunter" | "hunts" | "hunting" | "predator" | "carnivore" | "prey" => {
                wild["diet"] = json!("prey")
            }
            "forage" | "forager" => wild["diet"] = json!("forage"),
            "nest" | "burrow" => wild["den"] = json!(word),
            "nests" | "nesting" => wild["den"] = json!("nest"),
            "burrows" | "burrowing" => wild["den"] = json!("burrow"),
            "breed" | "breeds" | "breeding" => wild["breed"] = json!(true),
            "no" => match cursor.next() {
                Some("breeding") => wild["breed"] = json!(false),
                Some("den" | "nest" | "burrow") => wild["den"] = json!("none"),
                _ => return Err("Try no breeding or no den.".into()),
            },
            "density" | "stride" | "lift" | "swing" => {
                let number = cursor
                    .next()
                    .ok_or_else(|| format!("Enter a value after {word}."))?
                    .parse::<f64>()?;
                let key = if word == "swing" {
                    "swing_seconds"
                } else {
                    word
                };
                model[key] = json!(number);
            }
            "wider" | "taller" | "longer" | "slimmer" => {
                let axis = match word {
                    "longer" => 0,
                    "taller" => 1,
                    _ => 2,
                };
                for shape in model["body"].as_array_mut().ok_or("Missing body")? {
                    let r = shape["radii"][axis].as_f64().ok_or("Missing radius")?;
                    shape["radii"][axis] = json!(r * if word == "slimmer" { 0.85 } else { 1.15 });
                }
            }
            "paint" => {
                let key = cursor.next().ok_or("Use paint <palette key> <color>.")?;
                let hex = cursor
                    .next()
                    .and_then(color)
                    .ok_or("Use a color name or #RRGGBB.")?;
                recolor(&mut model, hex, Some(key))?;
            }
            _ if color(word).is_some() => recolor(&mut model, color(word).unwrap(), None)?,
            _ if word.parse::<u8>().is_ok() && cursor.next_if_eq(&"legs").is_some() => {
                pairs(&mut model, word.parse()?)?
            }
            _ => {
                return Err(
                    format!("Unknown word ‘{word}’. Open Examples for supported edits.").into(),
                )
            }
        }
        changed = true;
    }
    if !changed {
        // The exact source selects an expedition save slot. Choosing
        // a built-in model and dropping its file should resume the same world.
        if base.is_some() {
            return Import::parse(source.to_owned());
        }
        return Err("Describe a creature or a change first.".into());
    }
    if wild.is_null() {
        model
            .as_object_mut()
            .ok_or("Missing model")?
            .remove("wildlife");
    } else {
        if wild["group"] == 1 && wild["breed"] == true {
            return Err("Breeding needs two or more founders. Try group 1 no breeding.".into());
        }
        if wild.get("habitat").is_none() {
            wild["habitat"] = json!(habitat);
        }
        model["wildlife"] = wild;
    }
    Import::parse(serde_json::to_string(&model)?)
}
