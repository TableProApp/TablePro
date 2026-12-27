//! The variables a line of PL/SQL may see.
//!
//! DBMS_DEBUG lists no variables: its GET_VALUE takes a name. PL/Scope would give exact declarations, but only for a
//! unit compiled for it. So the names come from the unit's source, and the server decides about each one: a name that
//! is not in scope comes back as no such object.

use std::collections::{HashMap, HashSet};

mod parser;
mod tokens;

use parser::Parser;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DeclarationKind {
    Parameter,
    Variable,
    Constant,
    Iterator,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Declaration {
    pub(super) name: String,
    is_quoted: bool,
    pub(super) type_text: Option<String>,
    pub(super) kind: DeclarationKind,
    // Neither for a variable of the package. A trigger and a package's initialization have blocks and no subprogram.
    subprogram: Option<usize>,
    block: Option<usize>,
}

impl Declaration {
    // GET_VALUE reads a path of identifiers: unquoted, `"a.b"` would be member B of A.
    pub(super) fn lookup_name(&self) -> String {
        match self.is_quoted {
            true => format!("\"{}\"", self.name),
            false => self.name.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Subprogram {
    name: String,
    header_line: u32,
    end_line: Option<u32>,
    parent: Option<usize>,
    is_definition: bool,
}

impl Subprogram {
    fn contains(&self, line: u32) -> bool {
        self.header_line <= line && self.end_line.is_none_or(|end| line <= end)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Block {
    start_line: u32,
    end_line: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DeclarationScan {
    declarations: Vec<Declaration>,
    subprograms: Vec<Subprogram>,
    blocks: Vec<Block>,
}

impl DeclarationScan {
    pub(super) fn new(source: &str) -> Self {
        Parser::new(tokens::of(source)).scan()
    }

    // Every overload: the first one entered is the one the debugger called.
    pub(super) fn header_lines(&self, name: &str) -> Vec<u32> {
        self.subprograms
            .iter()
            .filter(|subprogram| subprogram.is_definition && subprogram.parent.is_none() && subprogram.name == name)
            .map(|subprogram| subprogram.header_line)
            .collect()
    }

    // 11.2 numbers a trigger's lines from the block it runs, and ALL_SOURCE from its header. `last` is the server's number
    // of the last line, which tells the two apart.
    pub(super) fn lines_before_block(&self, last: u32) -> u32 {
        let block = self.blocks.first();
        let Some((start, end)) = block.and_then(|block| Some((block.start_line, block.end_line?))) else {
            return 0;
        };
        let before = start.saturating_sub(1);
        match end.saturating_sub(before) == last {
            true => before,
            false => 0,
        }
    }

    fn innermost_subprogram(&self, line: u32) -> Option<usize> {
        self.subprograms
            .iter()
            .enumerate()
            .filter(|(_, subprogram)| subprogram.is_definition && subprogram.contains(line))
            .max_by_key(|(_, subprogram)| subprogram.header_line)
            .map(|(index, _)| index)
    }

    // The parameters and locals of the subprogram that runs at `line`, then those of each one around it, then those of
    // the blocks that no subprogram holds.
    pub(super) fn candidates(&self, line: u32) -> Vec<&Declaration> {
        let around = std::iter::successors(self.innermost_subprogram(line), |index| {
            self.subprograms.get(*index).and_then(|subprogram| subprogram.parent)
        });
        let visible: Vec<&Declaration> = around
            .map(Some)
            .chain([None])
            .flat_map(|subprogram| {
                self.declarations
                    .iter()
                    .filter(move |declaration| declaration.subprogram == subprogram)
            })
            .filter(|declaration| self.encloses(declaration.block, line))
            .collect();
        // Blocks are numbered as they open, so of those around one line the innermost has the highest number.
        let mut innermost: HashMap<&str, Option<usize>> = HashMap::new();
        for declaration in &visible {
            let block = innermost.entry(&declaration.name).or_default();
            *block = (*block).max(declaration.block);
        }
        let mut seen = HashSet::new();
        visible
            .into_iter()
            .filter(|declaration| {
                innermost.get(declaration.name.as_str()) == Some(&declaration.block) && seen.insert(&declaration.name)
            })
            .collect()
    }

    fn encloses(&self, block: Option<usize>, line: u32) -> bool {
        block
            .and_then(|block| self.blocks.get(block))
            .is_some_and(|block| block.start_line <= line && block.end_line.is_none_or(|end| line <= end))
    }

    pub(super) fn package_variables(&self) -> impl Iterator<Item = &Declaration> {
        self.declarations
            .iter()
            .filter(|declaration| declaration.subprogram.is_none() && declaration.block.is_none())
    }
}

#[cfg(test)]
mod tests;
