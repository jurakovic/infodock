//! All sensor types (INTERNALS.md, Sensors), and the operations that need them: creating the sensor
//! for a layout entry, and filling machine-derived props.

use std::collections::HashMap;
use std::sync::LazyLock;

use super::placeholder::Placeholder;
use super::schema;
use super::{DefaultsCtx, Props, Sensor, SensorType, State};
use crate::config::model::{Layout, SensorInstance};
use crate::i18n::t;
use crate::platform::Capabilities;

/// The sensor types of this version.
static REGISTRY: LazyLock<Registry> = LazyLock::new(|| {
    Registry::new(vec![
        &super::text::TextType,
        &super::image::ImageType,
        &super::spacer::SpacerType,
        &super::cpu::CpuMeterType,
        &super::cpu::CpuGraphType,
        &super::cpu::CpuDualType,
        &super::memory::MEMORY_METER,
        &super::memory::MEMORY_GRAPH,
        &super::memory::SWAP_METER,
        &super::memory::SWAP_GRAPH,
        &super::disk::DiskMeterType,
        &super::network::NetworkGraphType,
        &super::date::DateType,
        &super::time::TimeType,
        &super::uptime::UptimeType,
        &super::shortcut::ShortcutType,
        &super::power::PowerType,
        &super::disk_launcher::DiskType,
        &super::recycle_bin::RecycleBinType,
        &super::battery::BatteryType,
        &super::wifi::WifiType,
        &super::folder_menu::FolderMenuType,
        &super::start_menu::StartMenuType,
        &super::eject_usb::EjectUsbType,
    ])
});

pub fn registry() -> &'static Registry {
    &REGISTRY
}

pub struct Registry {
    types: Vec<&'static dyn SensorType>,
}

impl Registry {
    pub fn new(types: Vec<&'static dyn SensorType>) -> Self {
        Self { types }
    }

    pub fn types(&self) -> &[&'static dyn SensorType] {
        &self.types
    }

    /// Whether the sensor for `instance` has properties to edit: its type is known, can run
    /// here and shows at least one field.
    pub fn editable(&self, instance: &SensorInstance, caps: &Capabilities) -> bool {
        self.get(&instance.kind).is_some_and(|ty| {
            let (props, _) = schema::resolve(ty.schema(), &instance.props, &Props::new());
            Self::available(ty, caps) && ty.schema().iter().any(|f| f.visible(&props))
        })
    }

    /// The localized name of the sensor type `kind`, or the id of an unknown type.
    pub fn type_name(&self, kind: &str) -> String {
        self.get(kind)
            .map_or_else(|| kind.to_owned(), |ty| t(ty.name()))
    }

    pub fn get(&self, id: &str) -> Option<&'static dyn SensorType> {
        self.types.iter().copied().find(|ty| ty.id() == id)
    }

    /// The type that imports the legacy type `legacy`.
    pub fn by_legacy_type(&self, legacy: &str) -> Option<&'static dyn SensorType> {
        self.types
            .iter()
            .copied()
            .find(|ty| ty.legacy_types().contains(&legacy))
    }

    /// Whether `ty` can run with `caps`.
    pub fn available(ty: &dyn SensorType, caps: &Capabilities) -> bool {
        ty.requires().iter().all(|&c| caps.has(c))
    }

    /// The sensor for a layout entry, or a placeholder if its type is unknown or cannot run
    /// here. Invalid stored props fall back to their defaults and are logged.
    pub fn create(
        &self,
        instance: &SensorInstance,
        state: &State,
        caps: &Capabilities,
    ) -> Box<dyn Sensor> {
        let Some(ty) = self.get(&instance.kind) else {
            return Box::new(Placeholder::unknown(&instance.kind));
        };
        if !Self::available(ty, caps) {
            return Box::new(Placeholder::unsupported(t(ty.name())));
        }
        let (props, ignored) = schema::resolve(ty.schema(), &instance.props, &Props::new());
        for i in ignored {
            tracing::warn!(
                "sensor {} ({}): ignoring invalid {} = {}",
                instance.id,
                instance.kind,
                i.key,
                i.value
            );
        }
        ty.create(&props, state).unwrap_or_else(|e| {
            tracing::error!("sensor type {} cannot read its props: {e}", ty.id());
            Box::new(Placeholder::unsupported(t(ty.name())))
        })
    }

    /// Gives `sensor`, created for an entry of the same type, the changed props of `instance`
    /// in place; `false` if it must be created anew (its type cannot run here, or the sensor
    /// cannot take them so).
    pub fn reconfigure(
        &self,
        instance: &SensorInstance,
        sensor: &mut dyn Sensor,
        caps: &Capabilities,
    ) -> bool {
        let Some(ty) = self.get(&instance.kind) else {
            return false;
        };
        if !Self::available(ty, caps) {
            return false;
        }
        let (props, _) = schema::resolve(ty.schema(), &instance.props, &Props::new());
        sensor.reconfigure(&props)
    }

    /// What the machine says for the machine-derived props of each sensor in `layout` that
    /// lacks some, by sensor id; for [`fill_machine_defaults`](Self::fill_machine_defaults).
    pub fn machine_defaults(&self, layout: &Layout, ctx: &DefaultsCtx) -> HashMap<String, Props> {
        layout
            .all()
            .filter_map(|instance| {
                let machine = self.machine_props(instance, ctx)?;
                Some((instance.id.clone(), machine))
            })
            .collect()
    }

    /// Stores the machine-derived props that entries of known types lack, so a
    /// sensor keeps its meaning when drives, the locale or the hardware change, from what
    /// [`machine_defaults`](Self::machine_defaults) said. Returns whether anything was added.
    pub fn fill_machine_defaults(
        &self,
        layout: &mut Layout,
        machine: &HashMap<String, Props>,
    ) -> bool {
        let mut changed = false;
        for instance in layout.all_mut() {
            if let Some(machine) = machine.get(&instance.id) {
                changed |= self.fill_machine_props(instance, machine);
            }
        }
        changed
    }

    /// What the machine says for the machine-derived props `instance` lacks; `None`, without
    /// asking it, when it lacks none or its type is unknown. Asked before the config store is
    /// locked: some types list the drives, which may wait for one that does not
    /// answer, while every thread's `get` waits for the lock.
    pub fn machine_props(&self, instance: &SensorInstance, ctx: &DefaultsCtx) -> Option<Props> {
        let ty = self.get(&instance.kind)?;
        let missing = schema::missing_machine_fields(ty.schema(), &instance.props);
        (!missing.is_empty()).then(|| ty.machine_defaults(ctx))
    }

    /// Stores the machine-derived props `instance` lacks from `machine`, what
    /// [`machine_props`](Self::machine_props) said (a field it has no valid value for takes its
    /// static default); returns whether it added any.
    pub fn fill_machine_props(&self, instance: &mut SensorInstance, machine: &Props) -> bool {
        let Some(ty) = self.get(&instance.kind) else {
            return false;
        };
        let missing = schema::missing_machine_fields(ty.schema(), &instance.props);
        if missing.is_empty() {
            return false;
        }
        for field in missing {
            let value = machine
                .get(field.key)
                .and_then(|v| schema::check(field, v))
                .unwrap_or_else(|| field.default.to_value());
            instance.props.insert(field.key.to_owned(), value);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::platform::Capability;
    use crate::platform::RectF;
    use crate::platform::recording::RecordingCanvas;
    use crate::sensors::Category;
    use crate::sensors::DrawCtx;
    use crate::sensors::test_support::{Clock, Echo, Harness};
    use crate::test_util::NO_PLATFORM;

    struct Battery;

    impl SensorType for Battery {
        fn id(&self) -> &'static str {
            "battery"
        }
        fn category(&self) -> Category {
            Category::System
        }
        fn name(&self) -> &'static str {
            "test.battery"
        }
        fn description(&self) -> &'static str {
            "test.battery.description"
        }
        fn requires(&self) -> &'static [Capability] {
            &[Capability::Battery]
        }
        fn create(&self, _props: &Props, _state: &State) -> serde_json::Result<Box<dyn Sensor>> {
            Ok(Box::new(Echo("battery".into())))
        }
    }

    fn registry() -> Registry {
        Registry::new(vec![&Clock, &Battery])
    }

    fn instance(kind: &str, props: Value) -> SensorInstance {
        SensorInstance {
            id: "s_test1".into(),
            kind: kind.into(),
            props: match props {
                Value::Object(m) => m,
                _ => Props::new(),
            },
        }
    }

    /// What `sensor` draws, after measuring.
    fn drawn(mut sensor: Box<dyn Sensor>) -> String {
        let h = Harness::new();
        sensor.measure(&h.layout());
        let mut canvas = RecordingCanvas::new(1.0);
        sensor.draw(
            &mut canvas,
            &DrawCtx {
                theme: &h.theme,
                rect: RectF::new(0.0, 0.0, 50.0, 28.0),
            },
        );
        canvas.dump()
    }

    #[test]
    fn creates_sensors_with_resolved_props() {
        let r = registry();
        let caps = Capabilities::default();
        let sensor = r.create(
            &instance("clock", json!({ "showSeconds": "yes", "use24h": false })),
            &State::new(),
            &caps,
        );
        assert!(
            drawn(sensor).contains("use24h=false showSeconds=false"),
            "invalid values fall back to their defaults"
        );
    }

    #[test]
    fn unknown_and_unsupported_types_become_placeholders() {
        let r = registry();
        let none = Capabilities::default();
        let unknown = r.create(&instance("cpu-graph", json!({})), &State::new(), &none);
        assert!(unknown.inactive());
        assert!(drawn(unknown).contains("\"cpu-graph\""));

        let unsupported = r.create(&instance("battery", json!({})), &State::new(), &none);
        assert!(unsupported.inactive());
        let with_battery = Capabilities {
            battery: true,
            ..Capabilities::default()
        };
        let supported = r.create(
            &instance("battery", json!({})),
            &State::new(),
            &with_battery,
        );
        assert!(!supported.inactive());
    }

    #[test]
    fn fills_missing_machine_defaults_once() {
        let r = registry();
        let mut layout = Layout {
            left: vec![instance("clock", json!({}))],
            center: vec![instance("unknown", json!({ "a": 1 }))],
            right: vec![instance("clock", json!({ "use24h": true }))],
        };
        let ctx = DefaultsCtx {
            platform: &NO_PLATFORM,
        };
        let machine = r.machine_defaults(&layout, &ctx);
        assert_eq!(machine.len(), 1, "only the sensor that lacks some asks");
        assert!(r.fill_machine_defaults(&mut layout, &machine));
        assert_eq!(layout.left[0].props["use24h"], false);
        assert_eq!(layout.right[0].props["use24h"], true, "stored values stay");
        assert_eq!(
            Value::Object(layout.center[0].props.clone()),
            json!({ "a": 1 })
        );
        assert!(r.machine_defaults(&layout, &ctx).is_empty());
        assert!(!r.fill_machine_defaults(&mut layout, &machine));
    }

    #[test]
    fn every_type_has_its_messages() {
        use crate::sensors::schema::FieldKind;
        let mut keys = Vec::new();
        for ty in &super::registry().types {
            keys.extend([ty.name(), ty.description(), ty.category().name()]);
            for field in ty.schema() {
                keys.push(field.label);
                keys.extend(field.description);
                match field.kind {
                    FieldKind::Select { options } => keys.extend(options.iter().map(|o| o.label)),
                    FieldKind::Slider { unit, .. } => keys.extend(unit),
                    _ => {}
                }
            }
        }
        let missing: Vec<_> = keys
            .into_iter()
            .filter(|k| !crate::i18n::exists(k))
            .collect();
        assert!(missing.is_empty(), "missing in en.json: {missing:?}");
    }

    #[test]
    fn only_a_graphs_interval_has_the_help_about_columns() {
        let help = Some("sensor.graph.field.interval.help");
        let helped: Vec<_> = (super::registry().types.iter())
            .filter(|ty| ty.schema().iter().any(|f| f.description == help))
            .map(|ty| ty.id())
            .collect();
        assert_eq!(
            helped,
            [
                "cpu-graph",
                "cpu-graph-dual",
                "memory-graph",
                "swap-graph",
                "network-graph"
            ]
        );
    }

    /// A select's options and the type's props (a serde enum, mostly) are two lists that must
    /// agree: an option the props cannot take would make a placeholder when chosen. Power modes
    /// and CPU series, which Settings lists from the machine, too.
    #[test]
    fn every_option_creates_its_sensor() {
        use crate::platform::PowerAction;
        use crate::sensors::schema::FieldKind;
        let mut checked = 0;
        for ty in &super::registry().types {
            for field in ty.schema() {
                let values: Vec<Value> = match field.kind {
                    FieldKind::Select { options } => {
                        options.iter().map(|o| o.value.to_value()).collect()
                    }
                    FieldKind::PowerMode => PowerAction::ALL
                        .iter()
                        .map(|a| Value::from(a.id()))
                        .collect(),
                    FieldKind::CpuSeries => ["total", "user", "system", "core0"]
                        .map(Value::from)
                        .to_vec(),
                    _ => continue,
                };
                for value in values {
                    let mut stored = Props::new();
                    stored.insert(field.key.to_owned(), value.clone());
                    let (props, ignored) = schema::resolve(ty.schema(), &stored, &Props::new());
                    assert!(ignored.is_empty(), "{} {}: {ignored:?}", ty.id(), field.key);
                    let created = ty.create(&props, &State::new());
                    assert!(
                        created.is_ok(),
                        "{} {} = {value}: {:?}",
                        ty.id(),
                        field.key,
                        created.err()
                    );
                    checked += 1;
                }
            }
        }
        assert!(checked > 40, "only {checked} options; is the scan broken?");
    }

    #[test]
    fn every_type_creates_a_sensor_from_its_defaults() {
        let caps = Capabilities {
            recycle_bin: true,
            start_menu: true,
            wifi: true,
            battery: true,
            eject: true,
            per_core_cpu: true,
            ..Capabilities::default()
        };
        for ty in &super::registry().types {
            let entry = instance(ty.id(), json!({}));
            let (props, _) = schema::resolve(ty.schema(), &entry.props, &Props::new());
            assert!(ty.create(&props, &State::new()).is_ok(), "{}", ty.id());
            assert!(
                !super::registry()
                    .create(&entry, &State::new(), &caps)
                    .inactive()
            );
        }
    }

    #[test]
    fn the_registry_ids_are_unique() {
        let ids: Vec<_> = super::registry().types.iter().map(|t| t.id()).collect();
        let unique: std::collections::HashSet<_> = ids.iter().collect();
        assert_eq!(ids.len(), unique.len());
    }
}
