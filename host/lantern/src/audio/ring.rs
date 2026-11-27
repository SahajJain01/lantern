//! A bounded block queue that drops the oldest block when full, so a slow consumer (the PC
//! player's pipe) never makes the producer (the hub) wait.

use std::collections::VecDeque;

/// At most `cap` blocks; a push past `cap` drops the oldest and counts it.
#[derive(Debug)]
pub struct Ring {
    cap: usize,
    blocks: VecDeque<Vec<u8>>,
    dropped: u64,
}

impl Ring {
    pub fn new(cap: usize) -> Self {
        let cap = cap.max(1);
        Ring {
            cap,
            blocks: VecDeque::with_capacity(cap),
            dropped: 0,
        }
    }

    /// Queues `block`, dropping the oldest one when the ring is full.
    pub fn push(&mut self, block: Vec<u8>) {
        if self.blocks.len() >= self.cap {
            self.blocks.pop_front();
            self.dropped += 1;
        }
        self.blocks.push_back(block);
    }

    pub fn pop(&mut self) -> Option<Vec<u8>> {
        self.blocks.pop_front()
    }

    /// Blocks dropped so far because the ring was full.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_drops_oldest() {
        let mut ring = Ring::new(3);
        for i in 1..=5u8 {
            ring.push(vec![i]);
        }
        assert_eq!(ring.pop(), Some(vec![3]));
        assert_eq!(ring.pop(), Some(vec![4]));
        assert_eq!(ring.pop(), Some(vec![5]));
        assert_eq!(ring.pop(), None);
        assert_eq!(ring.dropped(), 2);
    }
}
