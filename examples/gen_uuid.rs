const UUID_DELAY_SVC_STR: &str = "7e20c8a7-5f47-4a75-9a9e-2d7af5f6b001";

fn main() {
    println!(
    "[{}]",
    str_to_uuid(UUID_DELAY_SVC_STR).unwrap()
        .iter()
        .map(|b| format!("{:#04x}", b))
        .collect::<Vec<_>>()
        .join(", ")
);
}

fn str_to_uuid(s: &str) -> Option<[u8; 16]> {
    let v_uuid = s.split("-").collect::<Vec<&str>>();
    let mut uuid = [0u8; 16];
    let mut count = 0;
    for &s in v_uuid.iter() {
        let n = s.len() / 2;
        for i in 0..n {
            if count >= 16 { return None; }
            if let Ok(u) = u8::from_str_radix(&s[2*i..2*(i+1)], 16) {
                uuid[15 - count] = u;
            } else { return None; }
            count += 1;
        }
    }
    if count == 16 {
        Some(uuid)
    } else {
        None
    }   
}