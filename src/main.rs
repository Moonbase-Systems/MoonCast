//! The plugin program: stdin and stdout speak with Bridge, one thread fetches camera pictures and
//! one runs the face model. stdout carries protocol lines only; the log goes to stderr.

mod runtime;

fn main() {
    runtime::run();
}
