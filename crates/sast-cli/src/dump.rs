use std::fmt::Debug;

pub(crate) fn debug_dump<T: Debug>(value: &T) -> String {
    format!("{value:#?}\n")
}
