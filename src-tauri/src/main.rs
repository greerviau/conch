use conch_lib::computer::{keys, speech};

fn main() {
    let mut arguments = std::env::args_os().skip(1);
    if arguments
        .next()
        .is_some_and(|first| first == speech::WORKER)
    {
        if let Some(folder) = arguments.next() {
            speech::worker(folder.as_ref());
        }
        return;
    }
    keys::take();
    conch_lib::run();
}
