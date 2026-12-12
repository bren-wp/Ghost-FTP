// Ghost FTP by Brendigo
//! Native FTP/FTPS mutation acceptance on disposable real server fixtures.

use super::*;
use ghostftp_lib::session::FtpSession;

async fn write_fixture(ftp: &Arc<FtpSession>, path: &str, bytes: &[u8]) -> Result<()> {
    let path = path.to_owned();
    let bytes = bytes.to_vec();
    ftp.with_stream(move |stream| {
        let mut reader = Cursor::new(bytes);
        stream.put_from_reader(&path, &mut reader)?;
        Ok(())
    })
    .await
}

async fn read_fixture(ftp: &Arc<FtpSession>, path: &str) -> Result<Vec<u8>> {
    let path = path.to_owned();
    ftp.with_stream(move |stream| {
        let mut bytes = Vec::new();
        stream.retr_to_writer(&path, &mut bytes)?;
        Ok(bytes)
    })
    .await
}

/// Two concurrent requests on the SAME authenticated control session must
/// not overwrite one another's destination. The losing source must survive
/// with its original bytes, and the session must remain usable. This is not
/// an atomicity guarantee across independent clients or server connections.
pub(super) async fn verify_same_session_mutations(
    ftp: &Arc<FtpSession>,
    fs: &FtpFs,
    base: &str,
) -> Result<()> {
    let root = format!("{base}/mutation-regression");
    let nested = format!("{root}/nested");
    let first = format!("{root}/first.bin");
    let second = format!("{root}/second.bin");
    let destination = format!("{root}/winner.bin");
    let hidden = format!("{nested}/.hidden.bin");
    let first_bytes = b"first independent rename payload";
    let second_bytes = b"second independent rename payload";
    fs.create_dir(&root).await?;
    fs.create_dir(&nested).await?;
    write_fixture(ftp, &first, first_bytes).await?;
    write_fixture(ftp, &second, second_bytes).await?;
    write_fixture(ftp, &hidden, b"nested hidden deletion fixture").await?;

    let (a, b) = tokio::join!(
        fs.rename(&first, &destination),
        fs.rename(&second, &destination)
    );
    let (winner, loser, winner_bytes, loser_bytes, refusal) = match (a, b) {
        (Ok(()), Err(error)) => (
            &first,
            &second,
            first_bytes.as_slice(),
            second_bytes.as_slice(),
            error,
        ),
        (Err(error), Ok(())) => (
            &second,
            &first,
            second_bytes.as_slice(),
            first_bytes.as_slice(),
            error,
        ),
        (a, b) => anyhow::bail!("expected exactly one FTP rename winner: {a:?}, {b:?}"),
    };
    anyhow::ensure!(
        refusal.to_string().contains("destination already exists"),
        "FTP concurrent rename failed for the wrong reason: {refusal:#}"
    );
    anyhow::ensure!(
        read_fixture(ftp, &destination).await?.as_slice() == winner_bytes,
        "FTP concurrent rename modified the winning file"
    );
    anyhow::ensure!(
        read_fixture(ftp, loser).await?.as_slice() == loser_bytes,
        "FTP concurrent rename lost or modified the losing source"
    );
    let listing = fs.list_dir(&root).await?;
    anyhow::ensure!(
        !listing.iter().any(|entry| entry.path == *winner),
        "FTP winning source still exists after rename"
    );

    // A real successful recursive deletion must remove the entire disposable
    // tree, including nested dotfiles, without affecting its parent.
    fs.delete(&root, true)
        .await
        .context("FTP recursive mutation fixture removal")?;
    let parent_listing = fs.list_dir(base).await?;
    anyhow::ensure!(
        !parent_listing
            .iter()
            .any(|entry| entry.name == "mutation-regression"),
        "FTP recursive deletion left its root directory behind"
    );
    Ok(())
}
