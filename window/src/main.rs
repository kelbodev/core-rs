//! `kelbo-window <url>`: la finestra di Kelbo come processo a parte, avviata da `kelbo` su Linux.
//! Così `kelbo` non è collegato a WebKitGTK e parte anche dove manca (WSL senza WSLg, server):
//! se questo eseguibile non si carica, `kelbo` resta il server e lo dice.
//! Si chiude quando l'utente chiude la finestra (uscita 0) o quando `kelbo` esce (fine dello
//! stdin, che `kelbo` tiene aperto finché è vivo).

fn main() {
    // il secondo argomento: il file in cui la finestra ricorda posizione e dimensione
    let mut args = std::env::args_os().skip(1);
    let (Some(url), state, None) = (
        args.next().and_then(|u| u.into_string().ok()),
        args.next().map(std::path::PathBuf::from),
        args.next(),
    ) else {
        eprintln!("Uso: kelbo-window <url di Kelbo> [file della posizione] (lo avvia kelbo)");
        std::process::exit(2);
    };
    if !kelbo_window::local_url(&url) {
        eprintln!("kelbo-window: solo http://127.0.0.1:<porta>/ o http://localhost:<porta>/");
        std::process::exit(2);
    }
    kelbo_window::run_until_stdin_closes(&url, state);
}
