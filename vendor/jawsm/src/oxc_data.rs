//! Compact, realm-local data construction using the shared literal encoding.
use super::*;
use crate::{data_kind, push_data_number, push_data_word, DATA_LITERAL_DEPTH, DATA_LITERAL_LIMIT, DATA_LITERAL_VALUES};

fn valid_key(p: &ObjectProperty<'_>) -> bool {
    !p.computed && !p.method && !p.shorthand && p.kind == PropertyKind::Init
        && matches!(p.key, PropertyKey::StaticIdentifier(_) | PropertyKey::StringLiteral(_))
        && p.key.static_name().unwrap().as_str() != Some("__proto__")
}

fn values(e: &Expression<'_>, depth: usize) -> Option<usize> {
    match e.get_inner_expression() {
        Expression::StringLiteral(s) => (s.value.encode_utf16().count() < DATA_LITERAL_LIMIT).then_some(1),
        Expression::NumericLiteral(_) | Expression::BooleanLiteral(_) | Expression::NullLiteral(_) => Some(1),
        Expression::UnaryExpression(u) if u.operator == U::UnaryNegation =>
            matches!(u.argument.get_inner_expression(), Expression::NumericLiteral(_)).then_some(1),
        Expression::ArrayExpression(a) if depth < DATA_LITERAL_DEPTH && a.elements.len() < DATA_LITERAL_LIMIT => {
            let mut count = 1;
            for element in &a.elements { count += values(element.as_expression()?, depth + 1)?; }
            Some(count)
        }
        Expression::ObjectExpression(o) if depth < DATA_LITERAL_DEPTH && o.properties.len() < DATA_LITERAL_LIMIT => {
            let mut count = 1;
            for property in &o.properties {
                let ObjectPropertyKind::ObjectProperty(p) = property else { return None; };
                if !valid_key(p) { return None; }
                count += values(&p.value, depth + 1)?;
            }
            Some(count)
        }
        _ => None,
    }
}

impl WasmTranslator {
    pub(super) fn oxc_data_literal(&mut self, e: &Expression<'_>) -> Option<(i32, bool)> {
        if values(e, 0)? < DATA_LITERAL_VALUES { return None; }
        let mut out = Vec::new();
        let mut keys = Vec::new();
        self.oxc_write_data(e, &mut out, &mut keys);
        let key = |position: usize| u32::from_le_bytes(out[position..position + 4].try_into().unwrap());
        if keys.iter().any(|&position| key(position) & 3 != 0) { return None; }
        let keyed = self.module.unit_data_base.is_some_and(|base| keys.iter().any(|&position| key(position) as usize >= base));
        let offset = self.module.add_raw_data_hinted(out);
        self.module.data_literal_keys.extend(keys.into_iter().map(|key| offset + key));
        Some((i32::try_from(offset).expect("data offset"), keyed))
    }

    fn oxc_write_data(&mut self, e: &Expression<'_>, out: &mut Vec<u8>, keys: &mut Vec<usize>) {
        match e.get_inner_expression() {
            Expression::StringLiteral(s) => {
                let length = s.value.encode_utf16().count();
                push_data_word(out, data_kind::STRING, length as u32);
                for unit in s.value.encode_utf16() { out.extend(unit.to_le_bytes()); }
                if length % 2 == 1 { out.extend([0, 0]); }
            }
            Expression::NumericLiteral(n) => push_data_number(out, n.value),
            Expression::UnaryExpression(u) => {
                let Expression::NumericLiteral(n) = u.argument.get_inner_expression() else { unreachable!("checked data") };
                push_data_number(out, -n.value);
            }
            Expression::BooleanLiteral(b) => push_data_word(out, if b.value { data_kind::TRUE } else { data_kind::FALSE }, 0),
            Expression::NullLiteral(_) => push_data_word(out, data_kind::NULL, 0),
            Expression::ArrayExpression(a) => {
                push_data_word(out, data_kind::ARRAY, a.elements.len() as u32);
                for element in &a.elements { self.oxc_write_data(element.as_expression().unwrap(), out, keys); }
            }
            Expression::ObjectExpression(o) => {
                // Preserve first insertion order and last value without quadratic
                // lookup for large objects. Small objects need no hash allocation.
                let mut members = Vec::with_capacity(o.properties.len());
                let mut positions = std::collections::HashMap::new();
                for property in &o.properties {
                    let ObjectPropertyKind::ObjectProperty(p) = property else { unreachable!("checked data") };
                    let name = p.key.static_name().unwrap();
                    let sym = if let Some(name) = name.as_str() { self.interner.get_or_intern(name) }
                        else {
                            let units: Vec<u16> = name.as_js_str().encode_utf16().collect();
                            self.interner.get_or_intern(units.as_slice())
                        };
                    let position = if o.properties.len() <= 16 {
                        members.iter().position(|(existing, _)| *existing == sym)
                    } else { positions.get(&sym).copied() };
                    if let Some(position) = position { members[position].1 = &p.value; }
                    else {
                        if o.properties.len() > 16 { positions.insert(sym, members.len()); }
                        members.push((sym, &p.value));
                    }
                }
                push_data_word(out, data_kind::OBJECT, members.len() as u32);
                for (key, value) in members {
                    self.write_data_literal_key(key, out, keys);
                    self.oxc_write_data(value, out, keys);
                }
            }
            _ => unreachable!("checked data"),
        }
    }
}
