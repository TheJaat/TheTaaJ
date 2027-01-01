//! A Huffman codebook as a binary tree, made from the standard's
//! (codeword, length) table (`tables`). Making it checks the table is a
//! prefix code with no gap (every node has both children), so a typing
//! or copying slip in a table is refused when a decoder is made, not
//! met as a wrong sample later. Decoding walks at most the book's
//! longest codeword (19 bits, the scalefactor book's) - bounded time
//! whatever the bits.

use crate::bits::Bits;
use alloc::vec::Vec;

/// A node's child: another node, a leaf (the codeword's index), or not
/// yet set (only while making the tree).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Child {
    Empty,
    Node(u16),
    Leaf(u16),
}

pub struct Book {
    nodes: Vec<[Child; 2]>,
}

/// Why a table is not a codebook.
#[derive(Debug, PartialEq)]
pub enum Malformed {
    /// A codeword of length 0 or over 32, or wider than its length.
    BadCode(usize),
    /// A codeword that starts another (or is the same).
    NotPrefixFree(usize),
    /// Some bit string reaches no codeword.
    Incomplete,
}

impl Book {
    pub fn new(table: &[(u32, u8)]) -> Result<Book, Malformed> {
        let mut nodes = alloc::vec![[Child::Empty; 2]];
        for (index, &(code, length)) in table.iter().enumerate() {
            if length == 0 || length > 32 || (length < 32 && code >> length != 0) {
                return Err(Malformed::BadCode(index));
            }
            let mut at = 0usize;
            for i in (0..length).rev() {
                let bit = ((code >> i) & 1) as usize;
                let last = i == 0;
                match nodes[at][bit] {
                    Child::Leaf(_) => return Err(Malformed::NotPrefixFree(index)),
                    Child::Node(next) if !last => at = usize::from(next),
                    Child::Node(_) => return Err(Malformed::NotPrefixFree(index)),
                    Child::Empty if last => nodes[at][bit] = Child::Leaf(index as u16),
                    Child::Empty => {
                        nodes.push([Child::Empty; 2]);
                        let next = nodes.len() - 1;
                        nodes[at][bit] = Child::Node(next as u16);
                        at = next;
                    }
                }
            }
        }
        if nodes.iter().any(|n| n.contains(&Child::Empty)) {
            return Err(Malformed::Incomplete);
        }
        Ok(Book { nodes })
    }

    /// The next codeword's index. A frame that ends inside a codeword
    /// gives index 0 with `bits.over` set: the caller checks `over`.
    pub fn decode(&self, bits: &mut Bits) -> usize {
        let mut at = 0usize;
        loop {
            match self.nodes[at][bits.bit() as usize] {
                Child::Leaf(index) => return usize::from(index),
                Child::Node(next) => at = usize::from(next),
                // `new` refuses a tree with an empty child.
                Child::Empty => return 0,
            }
            if bits.over {
                return 0;
            }
        }
    }
}
