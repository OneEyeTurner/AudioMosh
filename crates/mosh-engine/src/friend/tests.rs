//! The book: what it keeps of a friends list, and the order a round asks it in.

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

/// A key of `friend`'s, `n`th noted.
fn numbered(friend: u64, n: u8) -> PeerId {
    let mut bytes = [n; 32];
    bytes[..8].copy_from_slice(&friend.to_be_bytes());
    PeerId(bytes)
}

fn friend_of(key: PeerId) -> u64 {
    u64::from_be_bytes(key.0[..8].try_into().unwrap())
}

fn asked(book: &FriendBook, answered: &[PeerId]) -> Vec<PeerId> {
    let round = book.round(|d| answered.contains(d));
    round.into_iter().map(|(device, _)| device).collect()
}

#[test]
fn a_round_asks_as_many_friends_as_it_has_room_for() {
    let mut book = FriendBook::default();
    for friend in 0..1000 {
        for n in 0..8 {
            book.note_device(friend, numbered(friend, n), PeerAddr::default());
        }
    }
    let round = asked(&book, &[]);
    assert_eq!(round.len(), MAX_DEVICES);
    let friends: std::collections::HashSet<u64> = round.iter().map(|k| friend_of(*k)).collect();
    assert_eq!(friends.len(), MAX_DEVICES);
    assert!(round.iter().all(|k| *k == numbered(friend_of(*k), 7)));
}

#[test]
fn a_round_takes_every_friends_best_device_before_any_second() {
    let mut book = book(&friend(&[1, 2], &[11], &[21]));
    let ada = [2, 1, 11, 21].map(key);
    assert_eq!(asked(&book, &[]), ada);
    // A device that answered is its friend's best, whatever its rank.
    assert_eq!(asked(&book, &[key(21)]), [21, 2, 1, 11].map(key));
    assert_eq!(asked(&book, &[key(11), key(1)]), [1, 11, 2, 21].map(key));

    // Bix has two, Cy one.
    let (bix, cy) = (2, 3);
    for (friend, n) in [(bix, 0), (bix, 1), (cy, 0)] {
        book.note_device(friend, numbered(friend, n), PeerAddr::default());
    }
    let round = asked(&book, &[numbered(cy, 0)]);
    assert_eq!(round.len(), 7);
    let (best, rest) = round.split_at(3);
    assert_eq!(best[0], numbered(cy, 0), "who answered goes first");
    for device in [key(2), numbered(bix, 1)] {
        assert!(best[1..].contains(&device), "{best:?}");
    }
    for device in [key(1), numbered(bix, 0)] {
        assert!(rest[..2].contains(&device), "{rest:?}");
    }
    assert_eq!(rest[2..], [11, 21].map(key));
}
