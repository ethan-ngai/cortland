use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::PathBuf,
    time::{Duration, Instant},
};
use uuid::Uuid;

const SYNC_INTERVAL: Duration = Duration::from_secs(10);
const RECORD_SIZE: usize = 40;

struct Record {
    revision: Uuid,
    sequence: u64,
    position: Duration,
}

impl Record {
    fn encode(&self) -> [u8; RECORD_SIZE] {
        let mut bytes = [0; RECORD_SIZE];
        bytes[0..16].copy_from_slice(self.revision.as_bytes());
        bytes[16..24].copy_from_slice(&self.sequence.to_le_bytes());
        bytes[24..32].copy_from_slice(&self.position.as_secs().to_le_bytes());
        bytes[32..36].copy_from_slice(&self.position.subsec_nanos().to_le_bytes());
        let checksum = crc32fast::hash(&bytes[..36]);
        bytes[36..].copy_from_slice(&checksum.to_le_bytes());
        bytes
    }

    fn decode(bytes: [u8; RECORD_SIZE]) -> Option<Self> {
        let checksum = u32::from_le_bytes(bytes[36..].try_into().unwrap());
        let nanos = u32::from_le_bytes(bytes[32..36].try_into().unwrap());
        if crc32fast::hash(&bytes[..36]) != checksum || nanos >= 1_000_000_000 {
            return None;
        }
        Some(Self {
            revision: Uuid::from_bytes(bytes[0..16].try_into().unwrap()),
            sequence: u64::from_le_bytes(bytes[16..24].try_into().unwrap()),
            position: Duration::new(u64::from_le_bytes(bytes[24..32].try_into().unwrap()), nanos),
        })
    }
}

fn newest_record(file: &mut File, revision: Option<Uuid>) -> io::Result<Option<(u64, Record)>> {
    file.rewind()?;
    let mut newest: Option<(u64, Record)> = None;
    for slot in 0..2 {
        let mut bytes = [0; RECORD_SIZE];
        match file.read_exact(&mut bytes) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(error) => return Err(error),
        }
        if let Some(record) = Record::decode(bytes)
            && revision.is_none_or(|id| id == record.revision)
            && newest
                .as_ref()
                .is_none_or(|(_, old)| record.sequence > old.sequence)
        {
            newest = Some((slot, record));
        }
    }
    Ok(newest)
}

pub(super) struct Playhead {
    pub(super) path: PathBuf,
    file: Option<File>,
    last_sync: Instant,
    dirty: bool,
}

impl Playhead {
    pub(super) fn new(path: PathBuf) -> Self {
        Self {
            path,
            file: None,
            last_sync: Instant::now(),
            dirty: false,
        }
    }

    pub(super) fn load(&self, revision: Uuid) -> io::Result<Option<Duration>> {
        let mut file = match File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        Ok(newest_record(&mut file, Some(revision))?.map(|(_, record)| record.position))
    }

    pub(super) fn write(
        &mut self,
        revision: Uuid,
        position: Duration,
        flush: bool,
        now: Instant,
    ) -> io::Result<()> {
        if self.file.is_none() {
            self.file = Some(
                OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(&self.path)?,
            );
        }
        let file = self.file.as_mut().unwrap();
        file.lock()?;
        let result = write_record(file, revision, position);
        let unlocked = file.unlock();
        result.and(unlocked)?;
        self.dirty = true;
        if flush || now.duration_since(self.last_sync) >= SYNC_INTERVAL {
            self.sync(now)?;
        }
        Ok(())
    }

    pub(super) fn sync(&mut self, now: Instant) -> io::Result<()> {
        if self.dirty {
            self.file.as_ref().unwrap().sync_data()?;
            self.last_sync = now;
            self.dirty = false;
        }
        Ok(())
    }
}

fn write_record(file: &mut File, revision: Uuid, position: Duration) -> io::Result<()> {
    // Leave the previous record intact until a complete replacement is visible.
    let (slot, sequence) =
        newest_record(file, None)?.map_or((0, 1), |(slot, record)| (1 - slot, record.sequence + 1));
    file.seek(SeekFrom::Start(slot * RECORD_SIZE as u64))?;
    file.write_all(
        &Record {
            revision,
            sequence,
            position,
        }
        .encode(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steady_playback_flushes_once_per_ten_checkpoints() {
        let directory = tempfile::tempdir().unwrap();
        let mut playhead = Playhead::new(directory.path().join("position"));
        let revision = Uuid::new_v4();
        let start = playhead.last_sync;
        let mut flushes = 0;
        for seconds in 1..=60 {
            let elapsed = Duration::from_secs(seconds);
            playhead
                .write(revision, elapsed, false, start + elapsed)
                .unwrap();
            flushes += usize::from(!playhead.dirty);
        }
        assert_eq!(flushes, 6);
        assert_eq!(std::fs::metadata(&playhead.path).unwrap().len(), 80);
        playhead
            .write(
                revision,
                Duration::from_secs(3),
                true,
                start + Duration::from_secs(61),
            )
            .unwrap();
        assert!(!playhead.dirty);
        assert_eq!(
            playhead.load(revision).unwrap(),
            Some(Duration::from_secs(3))
        );
    }

    #[test]
    fn a_partial_record_leaves_the_previous_checkpoint_readable() {
        let directory = tempfile::tempdir().unwrap();
        let mut playhead = Playhead::new(directory.path().join("position"));
        let revision = Uuid::new_v4();
        let now = playhead.last_sync;
        let position = Duration::from_secs(17);
        playhead.write(revision, position, false, now).unwrap();
        let partial = Record {
            revision,
            sequence: 2,
            position: Duration::from_secs(25),
        }
        .encode();
        let file = playhead.file.as_mut().unwrap();
        file.seek(SeekFrom::Start(RECORD_SIZE as u64)).unwrap();
        file.write_all(&partial[..32]).unwrap();
        assert_eq!(playhead.load(revision).unwrap(), Some(position));
        assert_eq!(playhead.load(Uuid::new_v4()).unwrap(), None);
    }
}
