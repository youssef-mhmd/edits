//! `sign-check` (M18): generates RSA-2048 (via aws-lc-rs) and ECDSA P-256
//! test certificates (.p12), signs PDFs incrementally (visible, picture
//! appearance, multi-signer, existing unsigned field, protected, Arabic
//! signer), checks validity/integrity/tampering, and leaves the signed PDFs
//! in `OUT_DIR` (default `corpus/files/sign-check`) for Acrobat Reader and
//! the UI/agent scenarios.

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use edits_craft::sign::{
    Appearance, Graphic, SignOptions, TrustStore, is_signed, open_id, pdf_date_now, sign_session, signatures,
    signatures_with_trust, test_id,
};
use edits_edit::pdf::crypt::Permissions;
use edits_edit::{Annot, Kind, Protection, Session, blank_pdf};

use crate::Res;

/// A small synthetic signature stroke picture (160 x 48 straight RGBA) and
/// its PNG encoding.
fn sample_signature_png() -> Res<(u32, u32, Vec<u8>, Vec<u8>)> {
    let (w, h) = (160u32, 48u32);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let mut put = |x: i32, y: i32| {
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (px, py) = (x + dx, y + dy);
                if px >= 0 && px < w as i32 && py >= 0 && py < h as i32 {
                    let i = ((py as u32 * w + px as u32) * 4) as usize;
                    rgba[i..i + 4].copy_from_slice(&[24, 52, 130, 255]);
                }
            }
        }
    };
    // A simple cursive wave across the box.
    for t in 0..400 {
        let u = t as f64 / 399.0;
        let x = (12.0 + u * 136.0) as i32;
        let y = (24.0 - (u * std::f64::consts::TAU * 2.5).sin() * 12.0 - u * 4.0) as i32;
        put(x, y);
    }
    let mut png_bytes = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut png_bytes, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header()?;
        writer.write_image_data(&rgba)?;
    }
    Ok((w, h, rgba, png_bytes))
}

/// A valid one-page PDF with an unsigned signature field (`ApprovalSig`) so
/// signing an existing field is tested end to end.
fn pdf_with_unsigned_field() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"%PDF-1.7\n");
    let mut offs = Vec::new();
    let objs: &[&[u8]] = &[
        b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [5 0 R] >> >>\nendobj\n",
        b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << /Font << /F1 6 0 R >> >> /Annots [5 0 R] >>\nendobj\n",
        b"4 0 obj\n<< /Length 70 >>\nstream\nBT /F1 18 Tf 50 760 Td (edits M18 certificate signature sample) Tj ET\nendstream\nendobj\n",
        b"5 0 obj\n<< /Type /Annot /Subtype /Widget /FT /Sig /T (ApprovalSig) /Rect [50 620 280 700] /P 3 0 R /F 4 >>\nendobj\n",
        b"6 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n",
    ];
    for o in objs {
        offs.push(out.len());
        out.extend_from_slice(o);
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offs {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes(),
    );
    out
}

pub fn run(out_dir: &Path) -> Res<bool> {
    std::fs::create_dir_all(out_dir)?;
    let t0 = Instant::now();

    // 1. Generate RSA-2048 (aws-lc-rs) and ECDSA P-256 test digital IDs.
    let rsa_p12 = test_id("Alice Example", true, "edits-rsa")?;
    let ec_p12 = test_id("Bob Example", false, "edits-ec")?;
    let ar_p12 = test_id("يوسف", false, "edits-ar")?;
    std::fs::write(out_dir.join("alice-rsa.p12"), &rsa_p12)?;
    std::fs::write(out_dir.join("bob-p256.p12"), &ec_p12)?;

    let alice = open_id(&rsa_p12, "edits-rsa")?;
    let bob = open_id(&ec_p12, "edits-ec")?;
    let arabic = open_id(&ar_p12, "edits-ar")?;

    // Wrong password must be refused cleanly.
    if !matches!(open_id(&rsa_p12, "wrong"), Err(edits_craft::Error::WrongPassword)) {
        return Err("wrong .p12 password was not refused with WrongPassword".into());
    }

    let (pw, ph, rgba, png_bytes) = sample_signature_png()?;
    std::fs::write(out_dir.join("sample-pic.png"), &png_bytes)?;
    let pic = Graphic::Image { width: pw, height: ph, rgba: Arc::new(rgba) };

    let mut trust = TrustStore::default();
    trust.certs.push(alice.certificate.clone());
    trust.certs.push(bob.certificate.clone());
    trust.certs.push(arabic.certificate.clone());

    let mut ok_count = 0usize;
    let mut check = |label: &str, cond: bool| -> Res<()> {
        if cond {
            ok_count += 1;
            println!("PASS  {label}");
            Ok(())
        } else {
            println!("FAIL  {label}");
            Err(format!("sign-check failed: {label}").into())
        }
    };

    // 2. RSA-2048 visible signature on a clean PDF (after an unsaved edit).
    let rsa_pdf = out_dir.join("rsa-signed.pdf");
    let base = blank_pdf(595.0, 842.0, 1, None);
    std::fs::write(&rsa_pdf, &base)?;
    {
        let mut s = Session::open(&rsa_pdf)?;
        check("unsigned file reports is_signed=false", !is_signed(&s)?)?;
        let mut a = Annot::new(0, Kind::Note);
        a.rect = [50.0, 720.0, 70.0, 740.0];
        a.contents = "Edited before signing".into();
        s.add(a)?;
        let opts = SignOptions {
            page: 0,
            rect: Some([50.0, 600.0, 290.0, 680.0]),
            reason: Some("Approved by Alice".into()),
            location: Some("Dubai".into()),
            date: pdf_date_now(),
            appearance: Appearance { reason: true, location: true, ..Appearance::default() },
            ..SignOptions::default()
        };
        let r = sign_session(&mut s, &rsa_pdf, &alice, &opts)?;
        check("RSA-2048 sign writes Signature1", r.field == "Signature1" && r.signer == "Alice Example")?;
        let bytes = std::fs::read(&rsa_pdf)?;
        check("RSA sign is incremental (base prefix unchanged)", bytes.starts_with(&base))?;
        let untrusted = signatures(&s)?;
        check(
            "RSA signature intact and whole, unknown when untrusted",
            untrusted.len() == 1 && untrusted[0].status == "unknown" && untrusted[0].intact && untrusted[0].whole,
        )?;
        let trusted = signatures_with_trust(Arc::new(bytes), "", &trust)?;
        check("RSA signature valid when trusted", trusted.len() == 1 && trusted[0].status == "valid")?;
    }

    // 3. ECDSA P-256 visible signature carrying a signature picture.
    let ec_pdf = out_dir.join("ec-picture-signed.pdf");
    std::fs::write(&ec_pdf, &base)?;
    {
        let mut s = Session::open(&ec_pdf)?;
        let opts = SignOptions {
            page: 0,
            rect: Some([50.0, 600.0, 310.0, 680.0]),
            reason: Some("Picture appearance".into()),
            date: pdf_date_now(),
            appearance: Appearance { reason: true, ..Appearance::default() },
            graphic: Some(pic.clone()),
            ..SignOptions::default()
        };
        let r = sign_session(&mut s, &ec_pdf, &bob, &opts)?;
        let trusted = signatures_with_trust(Arc::new(std::fs::read(&ec_pdf)?), "", &trust)?;
        check(
            "ECDSA P-256 with picture appearance valid and whole",
            r.field == "Signature1" && trusted.len() == 1 && trusted[0].status == "valid" && trusted[0].whole,
        )?;
    }

    // 4. Multi-signature: Alice signs -> unsaved comment -> Bob signs -> Alice still intact!
    let multi_pdf = out_dir.join("multi-signed.pdf");
    std::fs::copy(&rsa_pdf, &multi_pdf)?;
    let after_alice = std::fs::read(&multi_pdf)?;
    {
        let mut s = Session::open(&multi_pdf)?;
        let mut note = Annot::new(0, Kind::Square);
        note.rect = [320.0, 700.0, 420.0, 760.0];
        s.add(note)?;
        let dirty = signatures(&s)?;
        check(
            "unsaved edit after signing named as comments change",
            dirty.len() == 1 && dirty[0].intact && !dirty[0].whole && dirty[0].changes.contains(&"comments"),
        )?;
        let opts = SignOptions {
            page: 0,
            rect: Some([310.0, 600.0, 550.0, 680.0]),
            reason: Some("Countersigned".into()),
            date: pdf_date_now(),
            appearance: Appearance { reason: true, ..Appearance::default() },
            graphic: Some(pic),
            ..SignOptions::default()
        };
        let r = sign_session(&mut s, &multi_pdf, &bob, &opts)?;
        let bytes = std::fs::read(&multi_pdf)?;
        check("second signature keeps first signed bytes untouched", bytes.starts_with(&after_alice))?;
        let both = signatures_with_trust(Arc::new(bytes.clone()), "", &trust)?;
        check(
            "both signatures valid; first notes allowed changes, second covers whole file",
            r.field == "Signature2"
                && both.len() == 2
                && both[0].status == "valid"
                && both[0].intact
                && !both[0].whole
                && both[0].changes_allowed
                && both[1].status == "valid"
                && both[1].intact
                && both[1].whole,
        )?;

        // Tampering a byte breaks both signatures.
        let mut broken = bytes;
        broken[12] ^= 0x55;
        let bad = signatures_with_trust(Arc::new(broken), "", &trust)?;
        check(
            "tampering invalidates both signatures",
            bad.len() == 2
                && bad[0].status == "invalid"
                && !bad[0].intact
                && bad[1].status == "invalid"
                && !bad[1].intact,
        )?;
    }

    // 5. Existing unsigned signature field.
    let unsigned_pdf = out_dir.join("unsigned-field.pdf");
    std::fs::write(&unsigned_pdf, pdf_with_unsigned_field())?;
    let field_pdf = out_dir.join("field-signed.pdf");
    std::fs::copy(&unsigned_pdf, &field_pdf)?;
    {
        let mut s = Session::open(&field_pdf)?;
        let before = signatures(&s)?;
        check(
            "unsigned signature field listed as unsigned",
            before.len() == 1
                && before[0].field == "ApprovalSig"
                && !before[0].signed
                && before[0].status == "unsigned",
        )?;
        let opts = SignOptions { field: Some("ApprovalSig".into()), date: pdf_date_now(), ..SignOptions::default() };
        let r = sign_session(&mut s, &field_pdf, &alice, &opts)?;
        let after = signatures_with_trust(Arc::new(std::fs::read(&field_pdf)?), "", &trust)?;
        check(
            "signing existing field fills ApprovalSig validly",
            r.field == "ApprovalSig" && after.len() == 1 && after[0].status == "valid" && after[0].whole,
        )?;
    }

    // 6. Protected (AES-256) document signed incrementally.
    let locked_pdf = out_dir.join("protected-signed.pdf");
    std::fs::write(&locked_pdf, &base)?;
    {
        let mut s = Session::open(&locked_pdf)?;
        let set = Protection::Set { user: "pw".into(), owner: "pw".into(), permissions: Permissions::default() };
        s.save_protected(&locked_pdf, &set)?;
        let before = std::fs::read(&locked_pdf)?;
        let opts = SignOptions {
            page: 0,
            rect: Some([50.0, 500.0, 260.0, 570.0]),
            date: pdf_date_now(),
            ..SignOptions::default()
        };
        sign_session(&mut s, &locked_pdf, &bob, &opts)?;
        let after = std::fs::read(&locked_pdf)?;
        let list = signatures_with_trust(Arc::new(after.clone()), "pw", &trust)?;
        check(
            "AES-256 protected PDF signs incrementally and verifies",
            after.starts_with(&before) && list.len() == 1 && list[0].status == "valid" && list[0].whole,
        )?;
    }

    // 7. Arabic signer name falls back cleanly without failing.
    let ar_pdf = out_dir.join("arabic-signer.pdf");
    std::fs::write(&ar_pdf, &base)?;
    {
        let mut s = Session::open(&ar_pdf)?;
        let opts = SignOptions {
            page: 0,
            rect: Some([50.0, 600.0, 260.0, 670.0]),
            date: pdf_date_now(),
            ..SignOptions::default()
        };
        let r = sign_session(&mut s, &ar_pdf, &arabic, &opts)?;
        let list = signatures_with_trust(Arc::new(std::fs::read(&ar_pdf)?), "", &trust)?;
        check(
            "Arabic signer falls back cleanly and verifies",
            r.left_out && list.len() == 1 && list[0].status == "valid" && list[0].signer.as_deref() == Some("يوسف"),
        )?;
    }

    println!(
        "\nsign-check: {ok_count} checks passed in {:.0} ms; sample files in {}",
        t0.elapsed().as_secs_f64() * 1000.0,
        out_dir.display()
    );
    Ok(true)
}
