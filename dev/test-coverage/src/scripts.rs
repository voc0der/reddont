//! Copies of the browser's scripts that count the lines they run.
use oxc_allocator::Allocator;
use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};
use std::collections::BTreeSet;

/// A script that calls `__hit("<name>:<line>")` before each statement, and the
/// lines that have one.
pub fn counting(name: &str, source: &str) -> (String, BTreeSet<usize>) {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::cjs()).parse();
    assert!(parsed.errors.is_empty(), "{name}: {:?}", parsed.errors);
    let mut counters = Counters { name, source, inserted: Vec::new(), lines: BTreeSet::new() };
    counters.visit_program(&parsed.program);
    let Counters { mut inserted, lines, .. } = counters;
    inserted.sort_by_key(|(at, _)| *at);
    let mut code = source.to_string();
    for (at, text) in inserted.iter().rev() {
        code.insert_str(*at, text);
    }
    (code, lines)
}

struct Counters<'s> {
    name: &'s str,
    source: &'s str,
    /// What goes in, and where in the source.
    inserted: Vec<(usize, String)>,
    lines: BTreeSet<usize>,
}

impl Counters<'_> {
    fn hit(&mut self, span: Span) -> String {
        let line = self.source[..span.start as usize].matches('\n').count() + 1;
        self.lines.insert(line);
        format!("__hit(\"{}:{line}\")", self.name)
    }

    /// Puts text around part of the source.
    fn wrap(&mut self, span: Span, before: String, after: &str) {
        self.inserted.push((span.start as usize, before));
        self.inserted.push((span.end as usize, after.into()));
    }

    /// Counts the body of an `if` or a loop that has no braces of its own.
    fn body(&mut self, body: &Statement) {
        if !matches!(body, Statement::BlockStatement(_)) {
            let hit = self.hit(body.span());
            self.wrap(body.span(), format!("{{{hit};"), "}");
        }
    }
}

impl<'a> Visit<'a> for Counters<'_> {
    fn visit_statements(&mut self, statements: &oxc_allocator::Vec<'a, Statement<'a>>) {
        for statement in statements {
            // Declaring a function runs nothing.
            if !matches!(statement, Statement::FunctionDeclaration(_)) {
                let hit = self.hit(statement.span());
                self.inserted.push((statement.span().start as usize, format!("{hit};")));
            }
        }
        walk::walk_statements(self, statements);
    }

    fn visit_if_statement(&mut self, statement: &IfStatement<'a>) {
        self.body(&statement.consequent);
        if let Some(alternate) = &statement.alternate {
            self.body(alternate);
        }
        walk::walk_if_statement(self, statement);
    }

    fn visit_for_statement(&mut self, statement: &ForStatement<'a>) {
        self.body(&statement.body);
        walk::walk_for_statement(self, statement);
    }

    fn visit_for_in_statement(&mut self, statement: &ForInStatement<'a>) {
        self.body(&statement.body);
        walk::walk_for_in_statement(self, statement);
    }

    fn visit_for_of_statement(&mut self, statement: &ForOfStatement<'a>) {
        self.body(&statement.body);
        walk::walk_for_of_statement(self, statement);
    }

    fn visit_while_statement(&mut self, statement: &WhileStatement<'a>) {
        self.body(&statement.body);
        walk::walk_while_statement(self, statement);
    }

    fn visit_do_while_statement(&mut self, statement: &DoWhileStatement<'a>) {
        self.body(&statement.body);
        walk::walk_do_while_statement(self, statement);
    }

    fn visit_arrow_function_expression(&mut self, function: &ArrowFunctionExpression<'a>) {
        if !function.expression {
            return walk::walk_arrow_function_expression(self, function);
        }
        // Its body is one expression, which the parser keeps as a statement.
        let expression = &function.body.statements[0];
        let hit = self.hit(expression.span());
        self.wrap(expression.span(), format!("({hit},"), ")");
        self.visit_formal_parameters(&function.params);
        walk::walk_statement(self, expression);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_statement_counts_its_line() {
        let source = "const a = 1;\nif (a) b();\nelse {\n\tc();\n}\nfunction d() {\n\treturn (x) =>\n\t\tx + 1;\n}\n";
        let (code, lines) = counting("a.js", source);
        assert_eq!(lines, BTreeSet::from([1, 2, 4, 7, 8]));
        let expected = [
            r#"__hit("a.js:1");const a = 1;"#,
            r#"__hit("a.js:2");if (a) {__hit("a.js:2");b();}"#,
            "else {",
            "\t__hit(\"a.js:4\");c();",
            "}",
            "function d() {",
            "\t__hit(\"a.js:7\");return (x) =>",
            "\t\t(__hit(\"a.js:8\"),x + 1);",
            "}\n",
        ];
        assert_eq!(code, expected.join("\n"));
    }
}
