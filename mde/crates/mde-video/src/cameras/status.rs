//! What the live layers are doing, in plain words (polish round 1): "radar 2 min ago", "aircraft 14",
//! "weather loading…", "news unavailable". A layer that has never loaded says loading; one that keeps
//! failing says unavailable instead of silently showing stale or no data.

use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Layer {
    Radar,
    Aircraft,
    Weather,
    Border,
    Alerts,
    News,
    Conditions,
}

impl Layer {
    pub fn name(self) -> &'static str {
        match self {
            Layer::Radar => "radar",
            Layer::Aircraft => "aircraft",
            Layer::Weather => "weather",
            Layer::Border => "border",
            Layer::Alerts => "alerts",
            Layer::News => "news",
            Layer::Conditions => "conditions",
        }
    }
}

#[derive(Debug, Default, Clone)]
struct State {
    last_ok: Option<f64>,
    fails_since_ok: u32,
    detail: Option<String>,
}

#[derive(Debug, Default)]
pub struct LayerStatus {
    layers: HashMap<Layer, State>,
}

/// Failures in a row before a layer is called unavailable.
pub const UNAVAILABLE_AFTER: u32 = 2;

impl LayerStatus {
    pub fn ok(&mut self, layer: Layer, now: f64, detail: Option<String>) {
        let s = self.layers.entry(layer).or_default();
        s.last_ok = Some(now);
        s.fails_since_ok = 0;
        s.detail = detail;
    }

    pub fn failed(&mut self, layer: Layer) {
        self.layers.entry(layer).or_default().fails_since_ok += 1;
    }

    /// Set the number of failures in a row (a worker keeps this count and resets it on success).
    pub fn set_fails(&mut self, layer: Layer, in_a_row: u32) {
        self.layers.entry(layer).or_default().fails_since_ok = in_a_row;
    }

    /// One line for a layer.
    pub fn line(&self, layer: Layer, now: f64) -> String {
        let name = layer.name();
        let Some(s) = self.layers.get(&layer) else { return format!("{name} loading…") };
        match s.last_ok {
            None if s.fails_since_ok >= UNAVAILABLE_AFTER => format!("{name} unavailable"),
            None => format!("{name} loading…"),
            Some(t) => {
                let base = match &s.detail {
                    Some(d) => format!("{name} {d}"),
                    None => format!("{name} {}", ago(now - t)),
                };
                if s.fails_since_ok >= UNAVAILABLE_AFTER { format!("{base} (stale, retrying)") } else { base }
            }
        }
    }

    /// What is worth saying about the layers: "all layers live" when every one has loaded and none is failing,
    /// otherwise only the ones still loading, unavailable or stale (one short line instead of a "just now" per layer).
    pub fn attention(&self, layers: &[Layer], now: f64) -> String {
        let problems: Vec<String> = layers
            .iter()
            .filter(|l| match self.layers.get(l) {
                None => true,
                Some(s) => s.last_ok.is_none() || s.fails_since_ok >= UNAVAILABLE_AFTER,
            })
            .map(|l| self.line(*l, now))
            .collect();
        if problems.is_empty() { "all layers live".into() } else { problems.join("  ·  ") }
    }

    /// All the given layers, joined for a status line.
    pub fn summary(&self, layers: &[Layer], now: f64) -> String {
        layers.iter().map(|l| self.line(*l, now)).collect::<Vec<_>>().join("  ·  ")
    }
}

/// "just now", "2 min ago", "1 h ago".
pub fn ago(secs: f64) -> String {
    let s = secs.max(0.0);
    if s < 45.0 {
        "just now".into()
    } else if s < 3600.0 {
        format!("{} min ago", (s / 60.0).round().max(1.0) as i64)
    } else {
        format!("{} h ago", (s / 3600.0).round() as i64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_line_names_only_what_needs_attention() {
        let mut s = LayerStatus::default();
        let all = [Layer::Radar, Layer::Aircraft];
        assert_eq!(s.attention(&all, 0.0), "radar loading…  ·  aircraft loading…");
        s.ok(Layer::Radar, 0.0, None);
        s.ok(Layer::Aircraft, 0.0, Some("14".into()));
        assert_eq!(s.attention(&all, 5.0), "all layers live");
        s.set_fails(Layer::Aircraft, 3);
        assert!(s.attention(&all, 5.0).contains("aircraft 14 (stale, retrying)"));
        assert!(!s.attention(&all, 5.0).contains("radar"), "healthy layers stay quiet");
    }

    #[test]
    fn a_layer_that_never_loaded_says_loading_then_unavailable_and_a_loaded_layer_shows_its_age_or_its_detail() {
        // Merged from `a_layer_that_never_loaded_says_loading_then_unavailable` and `a_loaded_layer_shows_its_age_or_its_detail`; each runs in its own closure.
        (|| {
        let mut s = LayerStatus::default();
        assert_eq!(s.line(Layer::Radar, 0.0), "radar loading…");
        s.failed(Layer::Radar);
        assert_eq!(s.line(Layer::Radar, 0.0), "radar loading…", "one failure is not yet a verdict");
        s.failed(Layer::Radar);
        assert_eq!(s.line(Layer::Radar, 0.0), "radar unavailable");
    })();
        (|| {
        let mut s = LayerStatus::default();
        s.ok(Layer::Radar, 100.0, None);
        s.ok(Layer::Aircraft, 100.0, Some("14".into()));
        assert_eq!(s.line(Layer::Radar, 110.0), "radar just now");
        assert_eq!(s.line(Layer::Radar, 100.0 + 125.0), "radar 2 min ago");
        assert_eq!(s.line(Layer::Aircraft, 105.0), "aircraft 14");
    })();
    }

    #[test]
    fn stale_data_is_labelled_stale_not_presented_as_fresh_and_a_workers_failure_count_drives_the_verdict() {
        // Merged from `stale_data_is_labelled_stale_not_presented_as_fresh` and `a_workers_failure_count_drives_the_verdict`; each runs in its own closure.
        (|| {
        let mut s = LayerStatus::default();
        s.ok(Layer::Weather, 0.0, None);
        s.failed(Layer::Weather);
        s.failed(Layer::Weather);
        assert_eq!(s.line(Layer::Weather, 600.0), "weather 10 min ago (stale, retrying)");
        s.ok(Layer::Weather, 700.0, None);
        assert_eq!(s.line(Layer::Weather, 701.0), "weather just now", "a success clears it");
    })();
        (|| {
        let mut s = LayerStatus::default();
        s.set_fails(Layer::News, 3);
        assert_eq!(s.line(Layer::News, 0.0), "news unavailable");
        s.set_fails(Layer::News, 0);
        assert_eq!(s.line(Layer::News, 0.0), "news loading…");
    })();
    }

    #[test]
    fn the_summary_joins_layers_in_the_order_given_and_age_wording() {
        // Merged from `the_summary_joins_layers_in_the_order_given` and `age_wording`; each runs in its own closure.
        (|| {
        let mut s = LayerStatus::default();
        s.ok(Layer::Radar, 0.0, None);
        assert_eq!(s.summary(&[Layer::Radar, Layer::News], 10.0), "radar just now  ·  news loading…");
    })();
        (|| {
        assert_eq!(ago(10.0), "just now");
        assert_eq!(ago(60.0), "1 min ago");
        assert_eq!(ago(3600.0 * 2.0), "2 h ago");
        assert_eq!(ago(-5.0), "just now");
    })();
    }
}
