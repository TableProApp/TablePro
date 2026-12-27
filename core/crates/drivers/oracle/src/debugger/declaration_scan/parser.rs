use super::tokens::{Token, TokenKind};
use super::{Block, Declaration, DeclarationKind, DeclarationScan, Subprogram};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Declare,
    Body,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Frame {
    Unit(Phase),
    Subprogram { index: usize, block: usize, phase: Phase },
    Block { block: usize, phase: Phase },
    Case,
    // The block of a FOR loop holds its index, from the FOR to the END LOOP.
    Loop(Option<usize>),
}

pub(super) struct Parser {
    tokens: Vec<Token>,
    position: usize,
    stack: Vec<Frame>,
    loop_block: Option<usize>,
    found: DeclarationScan,
}

impl Parser {
    pub(super) fn new(tokens: Vec<Token>) -> Self {
        Self {
            tokens,
            position: 0,
            stack: Vec::new(),
            loop_block: None,
            found: DeclarationScan {
                declarations: Vec::new(),
                subprograms: Vec::new(),
                blocks: Vec::new(),
            },
        }
    }

    pub(super) fn scan(mut self) -> DeclarationScan {
        self.unit_header();
        while let Some(token) = self.current().cloned() {
            match self.stack.last() {
                None => self.outside(&token),
                Some(
                    Frame::Unit(Phase::Declare)
                    | Frame::Subprogram {
                        phase: Phase::Declare, ..
                    }
                    | Frame::Block {
                        phase: Phase::Declare, ..
                    },
                ) => self.declaration(&token),
                Some(_) => self.body(&token),
            }
        }
        let DeclarationScan {
            mut declarations,
            subprograms,
            blocks,
        } = self.found;
        // A forward declaration's parameters are nobody's locals.
        declarations.retain(|declaration| {
            declaration
                .subprogram
                .and_then(|index| subprograms.get(index))
                .is_none_or(|subprogram| subprogram.is_definition)
        });
        DeclarationScan {
            declarations,
            subprograms,
            blocks,
        }
    }

    fn current(&self) -> Option<&Token> {
        self.tokens.get(self.position)
    }

    fn current_is_word(&self, words: &[&str]) -> bool {
        self.current().is_some_and(|token| token.is_word(words))
    }

    fn skip_to_word(&mut self, words: &[&str]) {
        while self.current().is_some_and(|token| !token.is_word(words)) {
            self.position += 1;
        }
    }

    fn skip_statement(&mut self) {
        let mut depth = 0;
        while let Some(token) = self.tokens.get(self.position) {
            self.position += 1;
            depth += depth_change(token);
            if depth <= 0 && token.is_symbol(";") {
                return;
            }
        }
    }

    fn open_block(&mut self, start_line: u32) -> usize {
        self.found.blocks.push(Block {
            start_line,
            end_line: None,
        });
        self.found.blocks.len() - 1
    }

    fn open(&mut self, line: u32, phase: Phase) {
        let block = self.open_block(line);
        self.stack.push(Frame::Block { block, phase });
    }

    fn close_frame(&mut self, line: u32) {
        let block = match self.stack.pop() {
            Some(Frame::Subprogram { index, block, .. }) => {
                if let Some(subprogram) = self.found.subprograms.get_mut(index) {
                    subprogram.end_line = Some(line);
                }
                Some(block)
            }
            Some(Frame::Block { block, .. }) => Some(block),
            Some(Frame::Loop(block)) => block,
            Some(Frame::Unit(_) | Frame::Case) | None => None,
        };
        if let Some(block) = block.and_then(|block| self.found.blocks.get_mut(block)) {
            block.end_line = Some(line);
        }
    }

    fn current_subprogram(&self) -> Option<usize> {
        self.stack.iter().rev().find_map(|frame| match frame {
            Frame::Subprogram { index, .. } => Some(*index),
            _ => None,
        })
    }

    fn current_block(&self) -> Option<usize> {
        self.stack.iter().rev().find_map(|frame| match frame {
            Frame::Subprogram { block, .. } | Frame::Block { block, .. } => Some(*block),
            _ => None,
        })
    }

    fn declare(
        &mut self,
        name: &Token,
        kind: DeclarationKind,
        type_tokens: &[Token],
        subprogram: Option<usize>,
        block: Option<usize>,
    ) {
        self.found.declarations.push(Declaration {
            name: name.text.clone(),
            is_quoted: name.kind == TokenKind::Quoted,
            type_text: type_text(type_tokens),
            kind,
            subprogram,
            block,
        });
    }

    // A standalone procedure or function is read as a subprogram.
    fn unit_header(&mut self) {
        if self.current_is_word(&["CREATE"]) {
            self.skip_to_word(&["PACKAGE", "PROCEDURE", "FUNCTION", "TYPE", "TRIGGER"]);
        }
        if self.current_is_word(&["PACKAGE", "TYPE"]) {
            self.skip_to_word(&["IS", "AS"]);
            self.position += 1;
            self.stack.push(Frame::Unit(Phase::Declare));
        } else if self.current_is_word(&["TRIGGER"]) {
            self.skip_to_word(&["DECLARE", "BEGIN", "COMPOUND"]);
            if self.current_is_word(&["COMPOUND"]) {
                let line = self.current().map_or(1, |token| token.line);
                self.position += 2;
                self.open(line, Phase::Declare);
            }
        }
    }

    // How many tokens open a section of a compound trigger, `BEFORE EACH ROW IS` for one.
    fn section_header(&self) -> Option<usize> {
        const HEADERS: [&[&str]; 5] = [
            &["BEFORE", "STATEMENT"],
            &["BEFORE", "EACH", "ROW"],
            &["AFTER", "EACH", "ROW"],
            &["AFTER", "STATEMENT"],
            &["INSTEAD", "OF", "EACH", "ROW"],
        ];
        let tokens = self.tokens.get(self.position..)?;
        HEADERS
            .iter()
            .find(|header| {
                let mut words = tokens.iter();
                header
                    .iter()
                    .all(|word| words.next().is_some_and(|token| token.is_word(&[word])))
                    && words.next().is_some_and(|token| token.is_word(&["IS", "AS"]))
            })
            .map(|header| header.len() + 1)
    }

    // How many words stand before a method of a type body. A variable may have the name of any of them.
    fn method_modifiers(&self) -> Option<usize> {
        const MODIFIERS: &[&str] = &[
            "MEMBER",
            "STATIC",
            "CONSTRUCTOR",
            "MAP",
            "ORDER",
            "OVERRIDING",
            "FINAL",
            "INSTANTIABLE",
        ];
        let tokens = self.tokens.get(self.position..)?;
        let length = tokens.iter().take_while(|token| token.is_word(MODIFIERS)).count();
        let method = tokens.get(length)?.is_word(&["PROCEDURE", "FUNCTION"]);
        (length > 0 && method).then_some(length)
    }

    fn outside(&mut self, token: &Token) {
        if token.is_word(&["PROCEDURE", "FUNCTION"]) {
            self.subprogram_header(token.line);
            return;
        }
        if token.is_word(&["DECLARE"]) {
            self.open(token.line, Phase::Declare);
        } else if token.is_word(&["BEGIN"]) {
            self.open(token.line, Phase::Body);
        }
        self.position += 1;
    }

    fn subprogram_header(&mut self, header_line: u32) {
        self.position += 1;
        let Some(name) = self.current().filter(|name| name.is_name()).cloned() else {
            return;
        };
        self.position += 1;
        let index = self.found.subprograms.len();
        self.found.subprograms.push(Subprogram {
            name: name.text,
            header_line,
            end_line: None,
            parent: self.current_subprogram(),
            is_definition: false,
        });
        // The first stop is on the header line, with the parameters already bound.
        let block = self.open_block(header_line);
        if self.current().is_some_and(|token| token.is_symbol("(")) {
            self.parameters(index, block);
        }
        let mut returns_self = false;
        let mut depth = 0;
        while let Some(token) = self.tokens.get(self.position) {
            depth += depth_change(token);
            self.position += 1;
            if depth == 0 && token.is_symbol(";") {
                return;
            }
            // A constructor returns SELF AS RESULT, and its body comes after that.
            let is_result = token.is_word(&["AS"]) && self.current_is_word(&["RESULT"]);
            if depth == 0 && token.is_word(&["IS", "AS"]) && !(is_result && returns_self) {
                break;
            }
            returns_self = token.is_word(&["SELF"]);
        }
        // A body in another language has no PL/SQL to step through.
        if self.current_is_word(&["LANGUAGE", "EXTERNAL"]) {
            self.skip_statement();
            return;
        }
        if let Some(subprogram) = self.found.subprograms.get_mut(index) {
            subprogram.is_definition = true;
        }
        self.stack.push(Frame::Subprogram {
            index,
            block,
            phase: Phase::Declare,
        });
    }

    fn parameters(&mut self, subprogram: usize, block: usize) {
        self.position += 1;
        let mut parts: Vec<Token> = Vec::new();
        let mut depth = 1;
        while let Some(token) = self.current().cloned() {
            self.position += 1;
            depth += depth_change(&token);
            let ends = depth == 0;
            if ends || (depth == 1 && token.is_symbol(",")) {
                self.parameter(&parts, subprogram, block);
                parts.clear();
            } else {
                parts.push(token);
            }
            if ends {
                return;
            }
        }
    }

    fn parameter(&mut self, parts: &[Token], subprogram: usize, block: usize) {
        let Some((name, rest)) = parts.split_first().filter(|(name, _)| name.is_name()) else {
            return;
        };
        let modes = rest
            .iter()
            .take_while(|token| token.is_word(&["IN", "OUT", "NOCOPY"]))
            .count();
        let type_tokens: Vec<Token> = rest
            .iter()
            .skip(modes)
            .take_while(|token| !token.is_symbol(":=") && !token.is_word(&["DEFAULT"]))
            .cloned()
            .collect();
        self.declare(
            name,
            DeclarationKind::Parameter,
            &type_tokens,
            Some(subprogram),
            Some(block),
        );
    }

    fn declaration(&mut self, token: &Token) {
        if token.is_word(&["BEGIN"]) {
            self.position += 1;
            if let Some(Frame::Unit(phase) | Frame::Subprogram { phase, .. } | Frame::Block { phase, .. }) =
                self.stack.last_mut()
            {
                *phase = Phase::Body;
            }
            return;
        }
        if token.is_word(&["END"]) {
            self.close_frame(token.line);
            self.skip_statement();
            return;
        }
        if token.is_word(&["PROCEDURE", "FUNCTION"]) {
            self.subprogram_header(token.line);
            return;
        }
        if let Some(length) = self.section_header() {
            self.position += length;
            self.open(token.line, Phase::Declare);
            return;
        }
        if let Some(length) = self.method_modifiers() {
            self.position += length;
            return;
        }
        if token.is_word(&["TYPE", "SUBTYPE", "CURSOR", "PRAGMA"]) || !token.is_name() {
            self.skip_statement();
            return;
        }
        self.position += 1;
        let kind = match self.current_is_word(&["CONSTANT"]) {
            true => DeclarationKind::Constant,
            false => DeclarationKind::Variable,
        };
        if kind == DeclarationKind::Constant {
            self.position += 1;
        }
        if !self.current_is_word(&["EXCEPTION"]) {
            let type_tokens = self.type_tokens();
            self.declare(
                token,
                kind,
                &type_tokens,
                self.current_subprogram(),
                self.current_block(),
            );
        }
        self.skip_statement();
    }

    fn type_tokens(&mut self) -> Vec<Token> {
        let mut found = Vec::new();
        let mut depth = 0;
        while let Some(token) = self.current().cloned() {
            depth += depth_change(&token);
            let ends = token.is_symbol(";") || token.is_symbol(":=") || token.is_word(&["DEFAULT", "NOT"]);
            if depth == 0 && ends {
                break;
            }
            found.push(token);
            self.position += 1;
        }
        found
    }

    fn body(&mut self, token: &Token) {
        self.position += 1;
        if token.is_word(&["BEGIN"]) {
            self.open(token.line, Phase::Body);
        } else if token.is_word(&["DECLARE"]) {
            self.open(token.line, Phase::Declare);
        } else if token.is_word(&["CASE"]) {
            self.stack.push(Frame::Case);
        } else if token.is_word(&["LOOP"]) {
            let block = self.loop_block.take();
            self.stack.push(Frame::Loop(block));
        } else if token.is_word(&["END"]) {
            self.end(token.line);
        } else if token.is_word(&["FOR"]) {
            self.loop_index();
        }
    }

    fn end(&mut self, line: u32) {
        let top = self.stack.last().copied();
        if self.current_is_word(&["LOOP"]) {
            self.position += 1;
            if matches!(top, Some(Frame::Loop(_))) {
                self.close_frame(line);
            }
        } else if self.current_is_word(&["IF"]) {
            self.position += 1;
        } else if self.current_is_word(&["CASE"]) {
            self.position += 1;
            if top == Some(Frame::Case) {
                self.stack.pop();
            }
        } else if top == Some(Frame::Case) {
            self.stack.pop();
        } else {
            self.close_frame(line);
            self.skip_statement();
        }
    }

    fn loop_index(&mut self) {
        let Some(name) = self.current().filter(|name| name.is_name()).cloned() else {
            return;
        };
        let loops = self
            .tokens
            .get(self.position + 1)
            .is_some_and(|token| token.is_word(&["IN"]));
        if loops {
            let block = self.open_block(name.line);
            self.loop_block = Some(block);
            self.declare(
                &name,
                DeclarationKind::Iterator,
                &[],
                self.current_subprogram(),
                Some(block),
            );
        }
    }
}

fn depth_change(token: &Token) -> i32 {
    i32::from(token.is_symbol("(")) - i32::from(token.is_symbol(")"))
}

fn type_text(tokens: &[Token]) -> Option<String> {
    let mut text = String::new();
    for token in tokens {
        let joins = token.kind == TokenKind::Symbol && ["(", ")", ",", "%", "."].contains(&token.text.as_str());
        if !text.is_empty() && !joins && !text.ends_with(['(', '%', '.']) {
            text.push(' ');
        }
        match token.kind {
            TokenKind::Quoted => text.push_str(&format!("\"{}\"", token.text)),
            _ => text.push_str(&token.text),
        }
    }
    (!text.is_empty()).then_some(text)
}
