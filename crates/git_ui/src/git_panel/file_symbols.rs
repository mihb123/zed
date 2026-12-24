use collections::HashMap;
use gpui::{App, Global, SharedString};
use serde::Deserialize;
use std::sync::Arc;
use util::ResultExt as _;

#[derive(Default, Deserialize)]
struct SymbolMap {
    default: String,
    extensions: HashMap<String, String>,
    names: HashMap<String, String>,
}

impl SymbolMap {
    fn symbol_for(&self, file_name: &str) -> &str {
        let file_name = file_name.to_lowercase();
        if let Some(symbol) = self.names.get(&file_name) {
            return symbol;
        }
        let mut remaining = file_name.as_str();
        while let Some((_, extension)) = remaining.split_once('.') {
            if let Some(symbol) = self.extensions.get(extension) {
                return symbol;
            }
            remaining = extension;
        }
        &self.default
    }
}

struct GlobalSymbolMap(Arc<SymbolMap>);

impl Global for GlobalSymbolMap {}

fn load(cx: &App) -> Arc<SymbolMap> {
    let map = cx
        .asset_source()
        .load("icons/symbols/symbols.json")
        .log_err()
        .flatten()
        .and_then(|bytes| serde_json::from_slice(&bytes).log_err())
        .unwrap_or_default();
    Arc::new(map)
}

pub(super) fn init(cx: &mut App) {
    if !cx.has_global::<GlobalSymbolMap>() {
        let map = load(cx);
        cx.set_global(GlobalSymbolMap(map));
    }
}

pub(super) fn icon_path(file_name: &str, cx: &App) -> Option<SharedString> {
    let map = &cx.try_global::<GlobalSymbolMap>()?.0;
    let symbol = map.symbol_for(file_name);
    (!symbol.is_empty()).then(|| format!("icons/symbols/{symbol}.svg").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundled_map() -> SymbolMap {
        serde_json::from_str(include_str!(
            "../../../../assets/icons/symbols/symbols.json"
        ))
        .expect("bundled symbol map should parse")
    }

    #[test]
    fn resolves_the_icons_used_in_the_reference_screenshot() {
        let map = bundled_map();
        for (file_name, symbol) in [
            ("GiftSetSettings.jsx", "react"),
            ("nohup.out", "document"),
            ("twig.yaml", "yaml"),
            ("CHANGELOG.md", "markdown"),
            ("20261222120720.sql", "database"),
            ("edit-order.js", "js"),
            ("OrderController.php", "php"),
        ] {
            assert_eq!(map.symbol_for(file_name), symbol, "{file_name}");
        }
    }

    #[test]
    fn falls_back_for_files_without_an_extension() {
        assert_eq!(bundled_map().symbol_for("some-unknown-file"), "document");
    }
}
