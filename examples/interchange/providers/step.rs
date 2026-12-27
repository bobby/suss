#![no_std]

#[unsafe(no_mangle)]
pub extern "C" fn step(x: u32) -> u32 {
    x.checked_add(1).unwrap_or(0)
}
