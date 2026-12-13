//! A vector with one entry per store of an island, held inline, so a step's arithmetic on a
//! landing allocates nothing.

use std::ops::{Deref, DerefMut};

/// The most stores an island takes.
pub(crate) const MOST: usize = 8;

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Lanes<T: Copy + Default = f64> {
    len: usize,
    values: [T; MOST],
}

impl<T: Copy + Default> Lanes<T> {
    pub(crate) fn new() -> Lanes<T> {
        Lanes {
            len: 0,
            values: [T::default(); MOST],
        }
    }

    /// `len` entries of `T::default()`.
    pub(crate) fn filled(len: usize) -> Lanes<T> {
        let mut out = Lanes::new();
        out.len = len.min(MOST);
        out
    }

    pub(crate) fn push(&mut self, value: T) {
        self.values[self.len] = value;
        self.len += 1;
    }
}

impl<T: Copy + Default> Default for Lanes<T> {
    fn default() -> Lanes<T> {
        Lanes::new()
    }
}

impl<T: Copy + Default> Deref for Lanes<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        &self.values[..self.len]
    }
}

impl<T: Copy + Default> DerefMut for Lanes<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        &mut self.values[..self.len]
    }
}

impl<T: Copy + Default> AsRef<[T]> for Lanes<T> {
    fn as_ref(&self) -> &[T] {
        self
    }
}

impl<T: Copy + Default> FromIterator<T> for Lanes<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Lanes<T> {
        let mut out = Lanes::new();
        for value in iter {
            out.push(value);
        }
        out
    }
}

impl<T: Copy + Default> IntoIterator for Lanes<T> {
    type Item = T;
    type IntoIter = std::iter::Take<std::array::IntoIter<T, MOST>>;
    fn into_iter(self) -> Self::IntoIter {
        self.values.into_iter().take(self.len)
    }
}

impl<'a, T: Copy + Default> IntoIterator for &'a Lanes<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<T: Copy + Default + std::fmt::Debug> std::fmt::Debug for Lanes<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}
