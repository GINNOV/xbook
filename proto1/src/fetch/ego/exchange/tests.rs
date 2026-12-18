use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

fn start(command: &mut Command, script: &str) -> Result<Child> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child.stdin.take().unwrap().write_all(script.as_bytes())?;
    Ok(child)
}

struct Fixture {
    archive: PathBuf,
    run: RunId,
}

impl Fixture {
    fn new() -> Result<Self> {
        let run = RunId::new()?;
        let archive = std::env::temp_dir().join(format!("research-{}", String::from(run)));
        fs::create_dir(&archive)?;
        Ok(Self { archive, run })
    }

    fn attempt(&self) -> Result<Exchange> {
        Exchange::new(&self.archive, self.run, 1)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.archive);
    }
}

// Node reads the complete module from stdin before executing any browser call.
const STUB: &str = r#"
async function createTaskSpace() {
  await fs.writeFile(dir + "/opened", "yes");
  const page = {
    goto() {},
    url: () => request.url,
    evaluate: (fn, arg) => arg?.href ? null : { title: "synthetic" },
    async waitForFunction(fn, arg, { timeout }) {
      if (timeout > 500) throw Error("Oversized wait");
      await fs.appendFile(dir + "/actions", "wait\n");
      await new Promise(resolve => setTimeout(resolve, timeout));
      throw Error("timeout");
    }
  };
  return {
    ownership: "agent",
    tabs: () => [{label:"p1", openedBy:"agent"}],
    page: () => page
  };
}
"#;

// Control probes use a local transport (including loopback for the opt-in
// probe). Adapter tests exercise the production transport against mock CDP.
fn control_probe(script: String) -> String {
    script.replace(
        include_str!("../../destination.mjs"),
        r#"async function navigate() {
          await step("goto", url);
          return {href: new URL(url).href};
        }"#,
    )
}

fn stub(exchange: &Exchange, kind: &str) -> Result<Child> {
    let script =
        control_probe(exchange.script("probe", true, "https://example.org", json!({"type":kind})));
    start(
        Command::new("node").args(["--input-type=module", "-"]),
        &format!("{STUB}\n{script}"),
    )
}

fn event(exchange: &mut Exchange, deadline: Instant) -> Result<Event> {
    while Instant::now() < deadline {
        if let Some(event) = exchange.next_event()? {
            eprintln!("event {} {event:?}", exchange.received);
            return Ok(event);
        }
        thread::sleep(Duration::from_millis(10));
    }
    anyhow::bail!("Timed out waiting for browser event")
}

fn interrupt(exchange: &mut Exchange, child: Child) -> Result<()> {
    assert!(child.stdin.is_none());
    let deadline = Instant::now() + Duration::from_secs(10);
    assert!(matches!(event(exchange, deadline)?, Event::Running {}));
    assert!(matches!(
        event(exchange, deadline)?,
        Event::Heartbeat { .. }
    ));
    thread::sleep(Duration::from_millis(50));
    for command in [Control::Pause, Control::Stop] {
        let start = Instant::now();
        exchange.send(command)?;
        loop {
            let response = event(exchange, start + Duration::from_secs(1))?;
            match (command, response) {
                (_, Event::Heartbeat { .. }) => continue,
                (Control::Pause, Event::Paused { command: 1 })
                | (Control::Stop, Event::Cancelled { command: 2 }) => break,
                (_, other) => anyhow::bail!("Unexpected response: {other:?}"),
            }
        }
        eprintln!(
            "{command:?} acknowledged after EOF in {:?}",
            start.elapsed()
        );
        assert!(start.elapsed() < Duration::from_secs(1));
    }
    let output = child.wait_with_output()?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

#[test]
fn after_eof_controls() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut old = fixture.attempt()?;
    let mut current = fixture.attempt()?;
    assert_ne!(old.dir, current.dir);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(current.dir.metadata()?.permissions().mode() & 0o777, 0o700);
    }
    let child = stub(&current, "youtube")?;
    let mut other = stub(&old, "resource")?;
    interrupt(&mut current, child)?;
    assert_eq!(fs::read_to_string(current.dir.join("actions"))?, "wait\n");
    assert!(other.wait()?.success());
    assert!(matches!(old.next_event()?, Some(Event::Running {})));
    assert!(matches!(old.next_event()?, Some(Event::Saved {value}) if value["title"]=="synthetic"));
    assert!(matches!(old.next_event()?, Some(Event::Completed {})));

    let late = current
        .dir
        .join(format!("event-{}.json", current.received + 1));
    fs::copy(old.dir.join("event-3.json"), &late)?;
    assert!(current.next_event()?.is_none());
    fs::write(
        late,
        json!({"id":current.id,"seq":current.received+1,"event":{"type":"completed"}}).to_string(),
    )?;
    assert!(current.next_event()?.is_none());
    assert!(fs::read_dir(&fixture.archive)?.next().is_none());
    let dir = current.dir.clone();
    drop(current);
    assert!(!dir.exists());
    eprintln!("One wait. Late results ignored. Research empty. Attempt removed.");
    Ok(())
}

#[test]
fn reject_invalid_events_without_advancing() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut exchange = fixture.attempt()?;
    let mut child = stub(&exchange, "unknown")?;
    assert!(child.wait()?.success());
    let first = exchange.dir.join("event-1.json");
    let bytes = fs::read(&first)?;
    fs::rename(&first, exchange.dir.join("event-1.json.tmp"))?;
    assert!(exchange.next_event()?.is_none());
    fs::write(&first, b"{")?;
    assert!(exchange.next_event().is_err());
    let other = fixture.attempt()?;
    for (field, invalid) in [
        ("version", json!(2)),
        ("run", json!(RunId::new()?)),
        ("operation", json!(2)),
        ("attempt", json!(other.id.attempt)),
    ] {
        let mut message: Value = serde_json::from_slice(&bytes)?;
        message["id"][field] = invalid;
        fs::write(&first, message.to_string())?;
        assert!(exchange.next_event().is_err());
    }
    let second = exchange.dir.join("event-2.json");
    let failure = fs::read(&second)?;
    fs::write(&first, &failure)?;
    assert!(exchange.next_event().is_err());
    fs::write(&first, &bytes)?;
    assert!(matches!(exchange.next_event()?, Some(Event::Running {})));
    fs::write(&second, &bytes)?;
    assert!(exchange.next_event().is_err());
    fs::write(second, failure)?;
    assert!(matches!(
        exchange.next_event()?,
        Some(Event::Failed { stopped: false, .. })
    ));
    Ok(())
}

#[test]
fn check_control_before_opening_a_page() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut exchange = fixture.attempt()?;
    exchange.send(Control::Stop)?;
    let mut child = stub(&exchange, "resource")?;
    assert!(child.wait()?.success());
    assert!(matches!(exchange.next_event()?, Some(Event::Running {})));
    assert!(matches!(
        exchange.next_event()?,
        Some(Event::Cancelled { command: 1 })
    ));
    assert!(!exchange.dir.join("opened").exists());
    Ok(())
}

#[test]
fn stop_rejects_success_already_in_transit() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut exchange = fixture.attempt()?;
    let mut child = stub(&exchange, "resource")?;
    assert!(child.wait()?.success());
    exchange.send(Control::Stop)?;
    assert!(matches!(exchange.next_event()?, Some(Event::Running {})));
    assert!(matches!(exchange.next_event()?, Some(Event::Saved { .. })));
    assert!(exchange.next_event().is_err());
    Ok(())
}

#[test]
#[ignore = "Opt-in background Ego Lite loopback compatibility check"]
fn ego_loopback() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}/", listener.local_addr()?);
    let server = thread::spawn(move || -> Result<()> {
        let (mut client, _) = listener.accept()?;
        for header in BufReader::new(&client).lines() {
            if header?.is_empty() {
                break;
            }
        }
        client.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n<title>Control probe</title>")?;
        Ok(())
    });
    let fixture = Fixture::new()?;
    let mut exchange = fixture.attempt()?;
    let name = format!("XBook probe {}", exchange.id.attempt);
    let script = exchange.script(&name, true, &url, json!({"type":"youtube","id":"absent"}));
    let child = start(&mut super::super::ego(), &control_probe(script))?;
    interrupt(&mut exchange, child)?;
    server.join().unwrap()?;
    let cleanup = Exchange::new(&fixture.archive, fixture.run, 2)?;
    let receipt = cleanup.media();
    let script =
        super::super::ownership_script(&name, &super::super::SpaceAction::Finish, &receipt);
    ensure!(start(&mut super::super::ego(), &script)?.wait()?.success());
    ensure!(fs::read(receipt)? == b"owned");
    Ok(())
}
