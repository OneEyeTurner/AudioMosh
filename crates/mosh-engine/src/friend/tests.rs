//! The book: what it keeps of a friends list.

use data_encoding::HEXLOWER;
use mosh_core::friends::Friends;
use serde_json::json;

use super::*;

const ADA: u64 = 80_351_110_224_678_912;

fn key(n: u8) -> PeerId {
    PeerId([n; 32])
}

/// Ada as `friends.json` holds her, with these keys in each of its three lists.
fn friend(vouched: &[u8], listed: &[u8], heard: &[u8]) -> Friends {
    let hex =
        |keys: &[u8]| -> Vec<String> { keys.iter().map(|n| HEXLOWER.encode(&key(*n).0)).collect() };
    let file = json!({ "friends": [{
        "id": ADA.to_string(),
        "devices": hex(vouched),
        "listed": hex(listed),
        "heard": hex(heard),
    }] });
    Friends::parse(&file.to_string()).unwrap()
}

fn book(friends: &Friends) -> FriendBook {
    let mut book = FriendBook::default();
    for friend in friends.iter() {
        book.note_friend(friend, |_| PeerAddr::default());
    }
    book
}

/// The keys the book holds for Ada, by their first byte, in order of the byte.
fn kept(book: &FriendBook) -> Vec<u8> {
    let mut kept: Vec<u8> = book.friends[&ADA].iter().map(|(key, _)| key.0[0]).collect();
    kept.sort();
    kept
}

#[test]
fn a_full_book_drops_the_heard_first_then_the_listed_and_no_vouched_key() {
    let vouched = [1, 2, 3, 4, 5, 6, 7, 8];
    let listed = [11, 12, 13, 14];
    let heard = [21, 22, 23, 24, 25, 26, 27, 28];
    assert_eq!(kept(&book(&friend(&vouched, &listed, &heard))), vouched);
    // Two heard keys find room, the newest two: the file holds the oldest first.
    assert_eq!(
        kept(&book(&friend(&[1, 2], &listed, &heard))),
        [1, 2, 11, 12, 13, 14, 27, 28]
    );
    assert_eq!(kept(&book(&friend(&[], &[], &[]))), [0u8; 0]);
}
