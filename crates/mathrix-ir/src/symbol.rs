use rustc_hash::FxHashMap;

/// Opaque identifier for an interned symbolic variable or user function name.
///
/// Deliberately does **not** implement `Ord` or `PartialOrd`: symbols must always be ordered
/// by their UTF-8 name string in [`SymbolTable`] so canonical ordering is independent of
/// insertion order (ADR-0003).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct SymbolId(u32);

impl SymbolId {
    /// Returns the raw zero-based index for dense per-table storage only.
    ///
    /// Never use this value for observable ordering or hashing across sessions.
    #[inline]
    pub fn raw(self) -> usize {
        self.0 as usize
    }
}

/// Compact bitflags recording known mathematical properties of a symbol or expression.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Assumptions(u16);

impl Assumptions {
    /// No assumptions recorded.
    pub const EMPTY: Self = Self(0);
    /// Symbol is known to be real (`∈ ℝ`).
    pub const REAL: Self = Self(1 << 0);
    /// Symbol is strictly positive (`> 0`, implies real and non-zero).
    pub const POSITIVE: Self = Self(1 << 1);
    /// Symbol is non-negative (`>= 0`, implies real).
    pub const NONNEGATIVE: Self = Self(1 << 2);
    /// Symbol is an integer (`∈ ℤ`, implies real).
    pub const INTEGER: Self = Self(1 << 3);
    /// Symbol is non-zero (`!= 0`).
    pub const NONZERO: Self = Self(1 << 4);

    /// Returns the union of two assumption sets.
    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Returns `true` if `self` contains all flags in `other`.
    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Returns `true` if no flags are set.
    #[inline]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Returns `true` if the symbol is known to be strictly positive.
    #[inline]
    pub const fn is_positive(self) -> bool {
        self.contains(Self::POSITIVE)
    }

    /// Returns `true` if the symbol is known to be non-negative (or positive).
    #[inline]
    pub const fn is_nonnegative(self) -> bool {
        self.contains(Self::NONNEGATIVE) || self.contains(Self::POSITIVE)
    }

    /// Returns `true` if the symbol is known to be non-zero (or positive).
    #[inline]
    pub const fn is_nonzero(self) -> bool {
        self.contains(Self::NONZERO) || self.contains(Self::POSITIVE)
    }

    /// Returns `true` if the symbol is known to be real.
    #[inline]
    pub const fn is_real(self) -> bool {
        self.contains(Self::REAL)
            || self.contains(Self::POSITIVE)
            || self.contains(Self::NONNEGATIVE)
            || self.contains(Self::INTEGER)
    }

    /// Returns `true` if the symbol is known to be an integer.
    #[inline]
    pub const fn is_integer(self) -> bool {
        self.contains(Self::INTEGER)
    }

    /// Returns the raw bit representation.
    #[inline]
    pub const fn bits(self) -> u16 {
        self.0
    }
}

/// Per-session bidirectional table mapping symbol names to [`SymbolId`]s and [`Assumptions`].
#[derive(Clone, Debug, Default)]
pub struct SymbolTable {
    names: Vec<String>,
    assumptions: Vec<Assumptions>,
    by_name: FxHashMap<String, SymbolId>,
}

impl SymbolTable {
    /// Creates an empty symbol table.
    pub fn new() -> Self {
        Self::default()
    }

    /// Interns `name` and returns its [`SymbolId`], reusing an existing entry if present.
    pub fn intern(&mut self, name: &str) -> SymbolId {
        if let Some(&id) = self.by_name.get(name) {
            return id;
        }
        let id = SymbolId(u32::try_from(self.names.len()).expect("symbol table overflow"));
        let owned = name.to_owned();
        self.names.push(owned.clone());
        self.assumptions.push(Assumptions::EMPTY);
        self.by_name.insert(owned, id);
        id
    }

    /// Looks up an existing symbol without inserting it.
    pub fn get(&self, name: &str) -> Option<SymbolId> {
        self.by_name.get(name).copied()
    }

    /// Resolves a [`SymbolId`] back to its UTF-8 name string.
    #[inline]
    pub fn name(&self, id: SymbolId) -> &str {
        &self.names[id.raw()]
    }

    /// Returns the recorded assumptions for `id`.
    #[inline]
    pub fn assumptions(&self, id: SymbolId) -> Assumptions {
        self.assumptions[id.raw()]
    }

    /// Adds assumption flags for `id`.
    pub fn assume(&mut self, id: SymbolId, flags: Assumptions) {
        let entry = &mut self.assumptions[id.raw()];
        *entry = entry.union(flags);
    }

    /// Replaces the assumption flags for `id`.
    pub fn set_assumptions(&mut self, id: SymbolId, flags: Assumptions) {
        self.assumptions[id.raw()] = flags;
    }

    /// Number of interned symbols.
    pub fn len(&self) -> usize {
        self.names.len()
    }

    /// Returns `true` if no symbols have been interned.
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// Iterates over all `(SymbolId, &str, Assumptions)` entries.
    pub fn iter(&self) -> impl Iterator<Item = (SymbolId, &str, Assumptions)> {
        self.names.iter().enumerate().map(|(i, name)| {
            let id = SymbolId(i as u32);
            (id, name.as_str(), self.assumptions[i])
        })
    }
}
