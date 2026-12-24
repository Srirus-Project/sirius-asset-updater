"""Reads Rust source files as far as the architecture check needs it.

This is a tokenizer with bracket matching, not a parser: it finds modules, imports, paths and log macros and
knows which items are test code. Macros are not expanded.
"""
import re

TOKEN = re.compile(
    r"""(?P<skip>\s+|//[^\n]*)
      | (?P<comment>/\*)
      | (?:b|c)?r(?P<hashes>\#*)".*?"(?P=hashes)
      | (?:b|c)?"(?:[^"\\]|\\.)*"
      | b?'(?:[^'\\]|\\(?:u\{[^}]*\}|x..|.))'
      | '\w+
      | (?:r\#)?[^\W\d]\w*
      | \d\w*(?:\.\d\w*)?
      | :: | => | .""",
    re.X | re.S,
)
COMMENT_MARK = re.compile(r"/\*|\*/")
NAME = re.compile(r"[^\W\d]")
CLOSING = {"(": ")", "[": "]", "{": "}"}
BLOCK_ITEMS = {"async", "enum", "extern", "fn", "impl", "macro_rules", "mod", "struct", "trait", "unsafe"}
SEMICOLON_ITEMS = {"const", "let", "static", "type", "use"}
CONTINUES_AFTER_BLOCK = {",", ";", ".", "?", "=>", "else"}
LOG_MACROS = {"trace", "debug", "info", "warn", "error", "event", "span"}
LOG_MACROS |= {level + "_span" for level in ("trace", "debug", "info", "warn", "error")}


def tokenize(text):
    """Tokens without comments, and the line of each. Literals keep their quotes, so no literal equals a mark."""
    tokens, lines, at, line = [], [], 0, 1
    while at < len(text):
        found = TOKEN.match(text, at)
        end = found.end()
        if found["comment"]:
            depth = 1
            while depth and (mark := COMMENT_MARK.search(text, end)):
                depth += 1 if mark[0] == "/*" else -1
                end = mark.end()
            end = len(text) if depth else end
        elif not found["skip"]:
            tokens.append(found[0])
            lines.append(line)
        line += text.count("\n", at, end)
        at = end
    return tokens, lines


def is_literal(token):
    return token.endswith(('"', "#")) and '"' in token


def literal(token):
    return token[token.index('"') + 1 : token.rindex('"')]


def split(tokens):
    """Split at the commas outside of brackets."""
    parts, depth = [[]], 0
    for token in tokens:
        depth += (token in CLOSING) - (token in CLOSING.values())
        if token == "," and not depth:
            parts.append([])
        else:
            parts[-1].append(token)
    return [part for part in parts if part]


def only_in_tests(predicate):
    """Whether a cfg predicate can hold in test builds only."""
    head, parts = predicate[0], split(predicate[2:-1])
    if head == "all":
        return any(only_in_tests(part) for part in parts)
    if head == "any":
        return bool(parts) and all(only_in_tests(part) for part in parts)
    return predicate == ["test"]


def is_test_attribute(body):
    if body[:2] == ["cfg", "("]:
        return only_in_tests(body[2:-1])
    path = body[: body.index("(")] if "(" in body else body
    return path[-1:] == ["test"]


class Source:
    """One Rust file: its tokens, which of them are test code, and the modules it declares."""

    def __init__(self, path, name):
        text = path.read_text(encoding="utf-8")
        self.path, self.name = path, name
        self.tokens, self.lines = tokenize(text)
        self.close = self._brackets()
        self.test = bytearray(len(self.tokens))
        self.test_lines = set()
        self.modules = []  # (enclosing inline modules, name, #[path], test)
        self._scan()
        self.imports = {}
        self.paths = []  # (index, segments) of product code
        self._collect_paths()
        self.length = len(text.split("\n")) - text.endswith("\n") - len(self.test_lines)

    def _brackets(self):
        close, open_marks = {}, []
        for index, token in enumerate(self.tokens):
            if token in CLOSING:
                open_marks.append(index)
            elif token in CLOSING.values() and open_marks:
                close[open_marks.pop()] = index
        return close

    def _scan(self):
        tokens, index, inline, overrides = self.tokens, 0, [], {}
        while index < len(tokens):
            while inline and index >= inline[-1][1]:
                inline.pop()
            if tokens[index : index + 3] == ["#", "!", "["]:
                end = self.close[index + 2]
                if is_test_attribute(tokens[index + 3 : end]):
                    self._mark(0, len(tokens))
                index = end + 1
            elif tokens[index : index + 2] == ["#", "["]:
                start, test, override = index, False, None
                while tokens[index : index + 2] == ["#", "["]:
                    end = self.close[index + 1]
                    body = tokens[index + 2 : end]
                    test |= is_test_attribute(body)
                    if body[:2] == ["path", "="]:
                        override = literal(body[2])
                    index = end + 1
                if test:
                    self._mark(start, self._item_end(index))
                overrides[self._skip_visibility(index)] = override
            elif tokens[index] == "mod" and tokens[index + 2 : index + 3] in ([";"], ["{"]):
                name = tokens[index + 1].removeprefix("r#")
                if tokens[index + 2] == "{":
                    inline.append((name, self.close[index + 2]))
                else:
                    parents = [parent for parent, _ in inline]
                    self.modules.append((parents, name, overrides.get(index), bool(self.test[index])))
                index += 3
            else:
                index += 1

    def _mark(self, start, end):
        self.test[start:end] = b"\1" * (end - start)
        if start < end:
            self.test_lines.update(range(self.lines[start], self.lines[end - 1] + 1))

    def _skip_visibility(self, index):
        if self.tokens[index : index + 1] == ["pub"]:
            index += 1
            if self.tokens[index : index + 1] == ["("]:
                index = self.close[index] + 1
        return index

    def _item_end(self, index):
        """The index after the item, statement, field or match arm at index."""
        tokens, index = self.tokens, self._skip_visibility(index)
        head = tokens[index : index + 2]
        block = head[0] in BLOCK_ITEMS or head[0] == "const" and head[1] in BLOCK_ITEMS
        semicolon = not block and head[0] in SEMICOLON_ITEMS
        while index < len(tokens):
            token = tokens[index]
            if token in CLOSING.values():  # the last field or arm has no comma
                return index
            if token == ";" or token == "," and not block and not semicolon:
                return index + 1
            index = self.close.get(index, index) + 1
            if token == "{" and not semicolon:
                if block or index == len(tokens) or tokens[index] not in CONTINUES_AFTER_BLOCK:
                    return index
        return index

    def _collect_paths(self):
        tokens, index = self.tokens, 0
        while index < len(tokens):
            start = index
            if tokens[index] == "use" and tokens[index + 1] != "<":
                index = tokens.index(";", index)
                tree = tokens[start + 1 : index]
                for path, alias in expand_use(tree):
                    self.imports[alias] = path
                    if not self.test[start]:
                        self.paths.append((start, path))
            elif NAME.match(tokens[index]) and not is_literal(tokens[index]):
                while tokens[index + 1 : index + 2] == ["::"] and NAME.match(tokens[index + 2]):
                    index += 2
                if index > start and not self.test[start]:
                    self.paths.append((start, tokens[start : index + 1 : 2]))
            index += 1

    def log_events(self):
        """Line, target tokens and field names of every event, span and #[instrument] in product code. The names of
        spans and #[instrument] are left out, because the log only writes events."""
        tokens = self.tokens
        for index, token in enumerate(tokens):
            if self.test[index]:
                continue
            if token in LOG_MACROS and tokens[index + 1] == "!" and index + 2 in self.close:
                arguments, sign = index + 2, ":"
            elif token == "instrument" and "".join(tokens[max(index - 4, 0) : index]).endswith(("#[", "#[tracing::")):
                arguments, sign = index + 1, "="
            else:
                continue
            target, parts = None, split(tokens[arguments + 1 : self.close.get(arguments, arguments)])
            for part in parts:
                if part[:2] == ["target", sign]:
                    target = part[2:]
            yield self.lines[index], target, [] if token.endswith("span") or sign == "=" else field_names(parts)

    def strings_of(self, name):
        """The strings in the constant array of this name."""
        for index, token in enumerate(self.tokens):
            if token == "const" and self.tokens[index + 1] == name:
                start = self.tokens.index("=", index)
                return [literal(value) for value in self.tokens[start : self.close.get(start + 1, start)] if is_literal(value)]
        return []

    def constants(self):
        """String constants declared in this file."""
        found = {}
        for index, token in enumerate(self.tokens):
            if token == "const" and self.tokens[index + 2 : index + 4] == [":", "&"]:
                value = self.tokens[self.tokens.index("=", index) + 1]
                if is_literal(value):
                    found[self.tokens[index + 1]] = literal(value)
        return found


def field_names(parts):
    """Names of the fields among the arguments of an event macro, up to its message."""
    names = []
    for part in parts:
        if is_literal(part[0]) and part[1:2] != ["="]:
            break
        if part[1:2] in ([":"], ["::"]) or part == ["parent"]:  # target, name, parent or level
            continue
        name = part[: part.index("=")] if "=" in part else part
        names.append("".join(literal(token) if is_literal(token) else token for token in name).lstrip("%?"))
    return names


def expand_use(tree, prefix=()):
    """All (path, name in scope) pairs of a use tree."""
    if "{" in tree and tree[-1] == "}":
        head = [token for token in tree[: tree.index("{")] if token != "::"]
        for part in split(tree[tree.index("{") + 1 : -1]):
            yield from expand_use(part, (*prefix, *head))
        return
    alias = None
    if "as" in tree:
        tree, alias = tree[: tree.index("as")], tree[-1]
    path = [*prefix, *(token for token in tree if token != "::")]
    if path[-1] == "self" and len(path) > 1:
        path.pop()
    yield path, alias or path[-1]
