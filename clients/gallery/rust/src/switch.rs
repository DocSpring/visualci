//! The gallery's switches (The markup): a dimension's segmented buttons or combobox, and the Version switch.

use std::collections::BTreeMap;

use crate::model::{Dimension, Model, Version, Versions};
use crate::render::{Choice, escape};

/// A dimension's switch: segmented buttons for two or three values, a select-only combobox for more.
fn dim_switch(d: &Dimension, keys: &[String], place: &str, current: &str, id: &str) -> String {
    let label = |k: &str| escape(&d.values.iter().find(|v| v.key == k).unwrap().label);
    let name = escape(&d.label);
    let key = &d.key;
    if keys.len() <= 3 {
        let buttons: String = keys
            .iter()
            .map(|k| format!(r#"<button type="button" data-vg-set="{k}" aria-pressed="false">{}</button>"#, label(k)))
            .collect();
        return format!(r#"<div class="vg-seg" role="group" aria-label="{name}" data-vg-dim="{key}">{buttons}</div>"#);
    }
    // "--" can't occur in a slug or a key, so these ids never meet another.
    let list = format!("{id}-{place}--{key}");
    let options: String = keys
        .iter()
        .map(|k| {
            format!(r#"<li role="option" id="{list}--{k}" data-vg-set="{k}" aria-selected="false">{}</li>"#, label(k))
        })
        .collect();
    format!(
        r#"<div class="vg-combo" data-vg-dim="{key}"><button type="button" class="vg-combo-button" role="combobox" aria-label="{name}" aria-haspopup="listbox" aria-expanded="false" aria-controls="{list}">{}</button><ul class="vg-combo-list" role="listbox" id="{list}" aria-label="{name}" hidden>{options}</ul></div>"#,
        label(current)
    )
}

/// The Version switch: Latest, then each reported version, the one shown chosen in the markup.
pub(crate) fn version_switch(model: &Model, versions: &Versions, id: &str) -> String {
    let latest = Version { key: "latest".into(), label: model.text.latest.clone(), manifest: versions.latest.clone() };
    let all: Vec<&Version> = std::iter::once(&latest).chain(&versions.list).collect();
    let name = escape(&model.text.version);
    let attrs = |x: &Version| format!(r#"data-vg-set="{}" data-vg-manifest="{}""#, x.key, escape(&x.manifest));
    if all.len() <= 3 {
        let buttons: String = all
            .iter()
            .map(|x| {
                format!(
                    r#"<button type="button" {} aria-pressed="{}">{}</button>"#,
                    attrs(x),
                    x.key == versions.current,
                    escape(&x.label)
                )
            })
            .collect();
        return format!(
            r#"<div class="vg-seg" role="group" aria-label="{name}" data-vg-dim="@version">{buttons}</div>"#
        );
    }
    let list = format!("{id}-version");
    let current = all.iter().find(|x| x.key == versions.current).unwrap_or(&all[0]);
    let options: String = all
        .iter()
        .map(|x| {
            format!(
                r#"<li role="option" id="{list}--{}" {} aria-selected="{}">{}</li>"#,
                x.key,
                attrs(x),
                x.key == versions.current,
                escape(&x.label)
            )
        })
        .collect();
    format!(
        r#"<div class="vg-combo" data-vg-dim="@version"><button type="button" class="vg-combo-button" role="combobox" aria-label="{name}" aria-haspopup="listbox" aria-expanded="false" aria-controls="{list}">{}</button><ul class="vg-combo-list" role="listbox" id="{list}" aria-label="{name}" hidden>{options}</ul></div>"#,
        escape(&current.label)
    )
}

/// A switch for each dimension with two or more of `values` (not the theme's without its switch).
pub(crate) fn switches(
    model: &Model,
    values: &BTreeMap<String, Vec<String>>,
    place: &str,
    current: &Choice,
    id: &str,
) -> String {
    model
        .dimensions
        .iter()
        .enumerate()
        .filter(|(_, d)| values[&d.key].len() > 1 && (d.key != "theme" || model.theme_switch))
        .map(|(i, d)| dim_switch(d, &values[&d.key], place, &current[i], id))
        .collect()
}
