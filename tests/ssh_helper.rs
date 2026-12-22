//! End-to-End: remote-manager-integriert-ssh startet ssh-keygen (statt ssh) mit einem passphrase-geschützten Schlüssel.
//! ssh-keygen fragt die Passphrase über SSH_ASKPASS (= remote-manager-integriert im Askpass-Modus) ab; der Helfer liefert sie einmalig.

use rmcore::sshpkg::SshPackage;
use std::process::{Command, Stdio};

#[test]
fn askpass_roundtrip_with_ssh_keygen() {
    let keygen = rmcore::launch::ssh_keygen_exe();
    let dir = std::env::temp_dir().join(format!("rm-ssh-test-{}", rmcore::model::new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let key = dir.join("enc_key");
    let created = Command::new(&keygen).args(["-q", "-t", "ed25519", "-N", "Phrase#1 ä", "-C", "rusttest", "-f"]).arg(&key).status();
    if created.is_err() {
        eprintln!("übersprungen: ssh-keygen nicht gefunden");
        return;
    }
    assert!(key.exists());

    let mut pkg = SshPackage::default();
    pkg.title = "Test".into();
    pkg.ssh_exe = keygen;
    pkg.args = vec!["-y".into(), "-f".into(), key.to_string_lossy().into()];
    pkg.passphrase = "Phrase#1 ä".into();
    pkg.auto_fill = true;
    let path = pkg.write().unwrap();

    let helper = env!("CARGO_BIN_EXE_remote-manager-integriert-ssh");
    let out = Command::new(helper).arg("run").arg(&path).stdin(Stdio::null()).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    println!("{text}\n{}", String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "Helfer-Exitcode {:?}", out.status.code());
    assert!(text.contains("ssh-ed25519 ") && text.contains("rusttest"), "öffentlicher Schlüssel erwartet");
    assert!(!path.exists(), "Startpaket muss gelöscht sein");
    let _ = std::fs::remove_dir_all(dir);
}
