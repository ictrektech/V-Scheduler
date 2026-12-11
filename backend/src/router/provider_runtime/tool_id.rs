fn radix36(mut number: u32) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut digits = Vec::new();
    loop {
        digits.push(DIGITS[(number % 36) as usize]);
        number /= 36;
        if number == 0 {
            break;
        }
    }
    digits.reverse();
    String::from_utf8(digits).unwrap()
}

pub(super) fn short_hash(value: &str) -> String {
    let mut left = 0xdeadbeef_u32;
    let mut right = 0x41c6ce57_u32;
    for unit in value.encode_utf16() {
        left = (left ^ u32::from(unit)).wrapping_mul(2654435761);
        right = (right ^ u32::from(unit)).wrapping_mul(1597334677);
    }
    left = (left ^ (left >> 16)).wrapping_mul(2246822507)
        ^ (right ^ (right >> 13)).wrapping_mul(3266489909);
    right = (right ^ (right >> 16)).wrapping_mul(2246822507)
        ^ (left ^ (left >> 13)).wrapping_mul(3266489909);
    radix36(right) + &radix36(left)
}

pub(super) fn chat(value: &serde_json::Value) -> serde_json::Value {
    let Some(id) = value.as_str() else {
        return value.clone();
    };
    let Some((call, item)) = id.split_once('|') else {
        return value.clone();
    };
    let clean = |part: &str| {
        part.chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                    ch
                } else {
                    '_'
                }
            })
            .collect::<String>()
    };
    let call = clean(call);
    let item = clean(item);
    let combined = if item.is_empty() {
        call.clone()
    } else {
        format!("{call}_{item}")
    };
    if combined.len() <= 40 {
        return combined.into();
    }
    let hash = short_hash(id);
    let hash = &hash[..hash.len().min(8)];
    let prefix = &call[..call.len().min(40 - hash.len() - 1)];
    format!("{prefix}_{hash}").into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn preserves_distinct_responses_items_in_chat_tool_history() {
        assert_eq!(chat(&json!("call:1|fc.A")), "call_1_fc_A");
        assert_eq!(chat(&json!("call_2")), "call_2");
        let first = chat(&json!(format!("call_1|{}:a", "item".repeat(40))));
        let second = chat(&json!(format!("call_1|{}:b", "item".repeat(40))));
        assert_ne!(first, second);
        assert!(first.as_str().unwrap().len() <= 40);
        assert!(second.as_str().unwrap().len() <= 40);
    }
}
