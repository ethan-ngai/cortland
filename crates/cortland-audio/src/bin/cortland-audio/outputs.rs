//! Session-local PCM routes. CPAL resolves unambiguous names at stream
//! creation. Never let an enumeration index silently select another device.
use super::Failure;
use cortland_core::{OutputDspSettings, PlaybackEngine};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const DEFAULT: &str = "default";
const UNAVAILABLE: Failure = Failure {
    code: "unavailable",
    message: "Refresh devices and choose an available output",
};

#[derive(Default)]
pub(super) struct Outputs {
    ids: BTreeMap<String, String>,
    serial: u64,
    settings: OutputDspSettings,
}

impl Outputs {
    pub fn refresh(&mut self, engine: &dyn PlaybackEngine) {
        self.update(
            engine
                .output_device_query()
                .map(|query| query())
                .unwrap_or_default(),
        );
    }

    fn update(&mut self, names: Vec<String>) {
        let mut previous = std::mem::take(&mut self.ids);
        for name in names {
            let id = previous.remove(&name).unwrap_or_else(|| {
                self.serial += 1;
                format!("pcm-{}", self.serial)
            });
            self.ids.insert(name, id);
        }
    }

    pub fn ids(&self) -> Vec<&str> {
        std::iter::once(DEFAULT)
            .chain(self.ids.values().map(String::as_str))
            .collect()
    }

    pub fn list(&self) -> Value {
        let selected = self.settings.output_device.as_deref();
        let mut devices =
            vec![json!({"id":DEFAULT,"name":"System Audio Output","active":selected.is_none()})];
        for (name, id) in &self.ids {
            let active = selected == Some(name.as_str());
            devices.push(json!({"id":id,"name":name,"active":active,"exclusive":active && self.settings.exclusive_mode}));
        }
        Value::Array(devices)
    }

    fn selection(&self, id: &str, exclusive: bool) -> Result<OutputDspSettings, Failure> {
        let name = match id {
            DEFAULT if exclusive => return Err(Failure::INVALID),
            DEFAULT => None,
            "" => return Err(Failure::INVALID),
            id => Some(
                self.ids
                    .iter()
                    .find_map(|(name, key)| (key == id).then(|| name.clone()))
                    .ok_or(UNAVAILABLE)?,
            ),
        };
        Ok(OutputDspSettings {
            output_device: name,
            exclusive_mode: exclusive,
            ..self.settings.clone()
        })
    }

    pub fn select(
        &mut self,
        engine: &mut dyn PlaybackEngine,
        id: &str,
        exclusive: bool,
    ) -> Result<(), Failure> {
        let next = self.selection(id, exclusive)?;
        if let Some(name) = &next.output_device {
            self.refresh(engine);
            if !self.ids.contains_key(name) {
                return Err(UNAVAILABLE);
            }
        }
        engine.set_output_settings(&next)?;
        self.settings = next;
        Ok(())
    }

    pub fn restore(&self, engine: &mut dyn PlaybackEngine) -> Result<(), Failure> {
        engine.set_output_settings(&self.settings)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_ids_survive_reordering_and_never_move_to_another_device() {
        let mut outputs = Outputs::default();
        outputs.update(vec!["Speaker".into(), "default".into()]);
        let id = outputs.ids["Speaker"].clone();
        assert_ne!(outputs.ids["default"], DEFAULT);
        outputs.update(vec!["A".into(), "Speaker".into()]);
        assert_eq!(outputs.ids["Speaker"], id);
        outputs.settings = outputs.selection(&id, true).unwrap();
        assert!(outputs.settings.exclusive_mode);
        assert_eq!(outputs.settings.output_device.as_deref(), Some("Speaker"));
        outputs.update(vec!["B".into()]);
        assert!(outputs.selection(&id, false).is_err());
        assert!(
            outputs
                .list()
                .as_array()
                .unwrap()
                .iter()
                .all(|row| row["active"] == false)
        );
        outputs.update(vec!["Speaker".into()]);
        assert_ne!(outputs.ids["Speaker"], id);
        assert_eq!(outputs.list()[1]["active"], true);
        assert_eq!(outputs.list()[1]["exclusive"], true);
        assert!(outputs.selection(DEFAULT, true).is_err());
        assert_eq!(
            outputs.selection(DEFAULT, false).unwrap(),
            OutputDspSettings::default()
        );
    }
}
