//! Stubbed WebAssembly plugin support for joplin-rs.
//!
//! The wasmi runtime is removed from this build; calling `plugin` produces an
//! error. The type/function surface is kept so the standard library still
//! compiles.

use ecow::EcoString;
use typst_syntax::{Span, Spanned};

use crate::diag::{SourceResult, StrResult, bail};
use crate::engine::Engine;
use crate::foundations::{Bytes, Module, Value, cast, func, scope};
use crate::loading::DataSource;

/// Loads a WebAssembly module.
#[func(scope)]
pub fn plugin(
    engine: &mut Engine,
    source: Spanned<DataSource>,
) -> SourceResult<Module> {
    let _ = (engine, source);
    bail!(Span::detached(), "WebAssembly plugins are not supported in this build")
}

#[scope]
impl plugin {
    /// Calls a plugin function that has side effects.
    #[func]
    pub fn transition(
        func: PluginFunc,
        #[variadic] arguments: Vec<Bytes>,
    ) -> StrResult<Module> {
        func.transition(arguments)
    }
}

/// A function loaded from a WebAssembly plugin.
#[derive(Debug, Clone, PartialEq, Hash)]
pub struct PluginFunc {
    name: EcoString,
}

impl PluginFunc {
    /// The name of the plugin function.
    pub fn name(&self) -> &EcoString {
        &self.name
    }

    /// Call the WebAssembly function with the given arguments.
    pub fn call(&self, _args: Vec<Bytes>) -> StrResult<Bytes> {
        bail!("WebAssembly plugins are not supported in this build")
    }

    /// Transition a plugin and turn the result into a module.
    pub fn transition(&self, _args: Vec<Bytes>) -> StrResult<Module> {
        bail!("WebAssembly plugins are not supported in this build")
    }
}

cast! {
    PluginFunc,
    self => Value::Func(self.into()),
    v: crate::foundations::Func => v.to_plugin().ok_or("expected plugin function")?.clone(),
}
