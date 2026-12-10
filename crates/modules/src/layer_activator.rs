use flexinput_core::{Module, ModuleDescriptor, ModuleRegistration, Signal};
use smallvec::SmallVec;

// ── Layer Activator ───────────────────────────────────────────────────────────
//
// A node whose input pins are layers. Its body lists the layers of the patch
// level it sits on and adds one Float input per layer; driving that input uses
// the layer the same way an Analog mapping card targeting `layer:{id}` would:
// Hold follows the signal's magnitude, while Toggle / On / Off treat values at
// or above 0.5 as a press.
//
// The descriptor is empty: rows are dynamic, tracked in `layer_rows` plus
// `input_pin_ids` (`layeract:{layer id}`), with the same shared schema as
// `flexinput_core::layers`. process() returns empty — the evaluator publishes
// real layer pins into the macro namespace.
#[derive(Default)]
pub struct LayerActivatorModule;

impl Module for LayerActivatorModule {
    fn descriptor() -> ModuleDescriptor {
        ModuleDescriptor {
            id: flexinput_core::layers::LAYER_ACTIVATOR_MODULE,
            display_name: "Layer Activator",
            category: "Utility",
            inputs: vec![],
            outputs: vec![],
        }
    }

    fn process(&mut self, _: &[Option<Signal>]) -> SmallVec<[Signal; 4]> {
        SmallVec::new()
    }
}

pub fn registrations() -> Vec<ModuleRegistration> {
    vec![ModuleRegistration {
        descriptor: LayerActivatorModule::descriptor(),
        factory: || Box::new(LayerActivatorModule),
    }]
}
