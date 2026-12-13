type Variable = "panel" | "has_active_note" | "editor_mode" | "is_dirty" | "has_selection" | "schema";
type Value = string | boolean;
export type KeymapFocusContext = Partial<Record<Variable, Value>>;

type Operand = { kind: "literal"; value: Value } | { kind: "variable"; name: Variable };
type Expression =
  | Operand
  | { kind: "not"; value: Expression }
  | { kind: "equal" | "not_equal"; left: Operand; right: Operand }
  | { kind: "and" | "or"; left: Expression; right: Expression };
type ValueKind = "boolean" | "string";
type Parsed = { expression: Expression; kind: ValueKind; terms: number; nodes: number; depth: number };

type Token =
  | { kind: "identifier"; value: Variable }
  | { kind: "string"; value: string }
  | { kind: "boolean"; value: boolean }
  | { kind: "operator"; value: "==" | "!=" | "!" | "&&" | "||" }
  | { kind: "left" | "right" }
  | { kind: "end" };

const stringVariables = new Set<Variable>(["panel", "editor_mode", "schema"]);
const booleanVariables = new Set<Variable>(["has_active_note", "is_dirty", "has_selection"]);
const maxBytes = 4096;
const maxNodes = 128;
const maxDepth = 16;

function lex(source: string): Token[] | null {
  const tokens: Token[] = [];
  let at = 0;
  while (at < source.length) {
    const char = source[at]!;
    if (/\s/.test(char)) {
      at++;
      continue;
    }
    const pair = source.slice(at, at + 2);
    if (pair === "==" || pair === "!=" || pair === "&&" || pair === "||") {
      tokens.push({ kind: "operator", value: pair });
      at += 2;
      continue;
    }
    if (char === "!") {
      tokens.push({ kind: "operator", value: "!" });
      at++;
      continue;
    }
    if (char === "(") {
      tokens.push({ kind: "left" });
      at++;
      continue;
    }
    if (char === ")") {
      tokens.push({ kind: "right" });
      at++;
      continue;
    }
    if (char === "'" || char === '"') {
      const quote = char;
      at++;
      let value = "";
      let closed = false;
      while (at < source.length) {
        const next = source[at]!;
        if (next === quote) {
          closed = true;
          at++;
          break;
        }
        if (next === "\\") {
          at++;
          const escaped = source[at++];
          if (escaped === quote || escaped === "\\") value += escaped;
          else if (escaped === "n") value += "\n";
          else if (escaped === "r") value += "\r";
          else if (escaped === "t") value += "\t";
          else return null;
        } else {
          value += next;
          at++;
        }
      }
      if (!closed) return null;
      tokens.push({ kind: "string", value });
      continue;
    }
    if (/[A-Za-z_]/.test(char)) {
      const start = at++;
      while (at < source.length && /[A-Za-z0-9_]/.test(source[at]!)) at++;
      const name = source.slice(start, at);
      if (name === "true" || name === "false") {
        tokens.push({ kind: "boolean", value: name === "true" });
      } else if (stringVariables.has(name as Variable) || booleanVariables.has(name as Variable)) {
        tokens.push({ kind: "identifier", value: name as Variable });
      } else return null;
      continue;
    }
    return null;
  }
  tokens.push({ kind: "end" });
  return tokens;
}

class Parser {
  private at = 0;

  constructor(private readonly tokens: Token[]) {}

  parse(): Parsed | null {
    const expression = this.parseOr(0);
    if (!expression || this.peek().kind !== "end" || expression.kind !== "boolean"
      || expression.nodes > maxNodes || expression.depth > maxDepth) {
      return null;
    }
    return expression;
  }

  private peek(): Token {
    return this.tokens[this.at] ?? { kind: "end" };
  }

  private take(): Token {
    const token = this.peek();
    if (token.kind !== "end") this.at++;
    return token;
  }

  private parseOr(depth: number): Parsed | null {
    let left = this.parseAnd(depth);
    while (left && this.isOperator("||")) {
      this.take();
      const right = this.parseAnd(depth);
      if (!right || left.kind !== "boolean" || right.kind !== "boolean") return null;
      left = {
        expression: { kind: "or", left: left.expression, right: right.expression },
        kind: "boolean",
        terms: left.terms + right.terms,
        nodes: left.nodes + right.nodes + 1,
        depth: Math.max(left.depth, right.depth) + 1,
      };
    }
    return left;
  }

  private parseAnd(depth: number): Parsed | null {
    let left = this.parseUnary(depth);
    while (left && this.isOperator("&&")) {
      this.take();
      const right = this.parseUnary(depth);
      if (!right || left.kind !== "boolean" || right.kind !== "boolean") return null;
      left = {
        expression: { kind: "and", left: left.expression, right: right.expression },
        kind: "boolean",
        terms: left.terms + right.terms,
        nodes: left.nodes + right.nodes + 1,
        depth: Math.max(left.depth, right.depth) + 1,
      };
    }
    return left;
  }

  private parseUnary(depth: number): Parsed | null {
    if (depth > maxDepth) return null;
    if (this.isOperator("!")) {
      this.take();
      const value = this.parseUnary(depth + 1);
      if (!value || value.kind !== "boolean") return null;
      return {
        ...value,
        expression: { kind: "not", value: value.expression },
        nodes: value.nodes + 1,
        depth: value.depth + 1,
      };
    }
    if (this.peek().kind === "left") {
      this.take();
      const value = this.parseOr(depth + 1);
      if (!value || this.take().kind !== "right") return null;
      return value;
    }
    return this.parseComparison();
  }

  private parseComparison(): Parsed | null {
    const left = this.parseValue();
    if (!left) return null;
    const op = this.peek();
    if (op.kind !== "operator" || (op.value !== "==" && op.value !== "!=")) return left;
    this.take();
    const right = this.parseValue();
    if (!right || left.kind !== right.kind) return null;
    return {
      expression: {
        kind: op.value === "==" ? "equal" : "not_equal",
        left: left.expression as Operand,
        right: right.expression as Operand,
      },
      kind: "boolean",
      terms: 1,
      nodes: left.nodes + right.nodes + 1,
      depth: Math.max(left.depth, right.depth) + 1,
    };
  }

  private parseValue(): Parsed | null {
    const token = this.take();
    if (token.kind === "string") {
      return { expression: { kind: "literal", value: token.value }, kind: "string", terms: 0, nodes: 1, depth: 1 };
    }
    if (token.kind === "boolean") {
      return { expression: { kind: "literal", value: token.value }, kind: "boolean", terms: 1, nodes: 1, depth: 1 };
    }
    if (token.kind !== "identifier") return null;
    const kind = stringVariables.has(token.value) ? "string" : "boolean";
    return {
      expression: { kind: "variable", name: token.value },
      kind,
      terms: kind === "boolean" ? 1 : 0,
      nodes: 1,
      depth: 1,
    };
  }

  private isOperator(value: "==" | "!=" | "!" | "&&" | "||"): boolean {
    const token = this.peek();
    return token.kind === "operator" && token.value === value;
  }
}

function parse(source: string): Parsed | null {
  let bytes = 0;
  for (const character of source) {
    const code = character.codePointAt(0)!;
    bytes += code <= 0x7f ? 1 : code <= 0x7ff ? 2 : code <= 0xffff ? 3 : 4;
    if (bytes > maxBytes) return null;
  }
  if (!source.trim()) return null;
  const tokens = lex(source);
  return tokens ? new Parser(tokens).parse() : null;
}

function valueOf(operand: Operand, context: KeymapFocusContext): Value | undefined {
  return operand.kind === "literal" ? operand.value : context[operand.name];
}

function evaluate(expression: Expression, context: KeymapFocusContext): boolean {
  switch (expression.kind) {
    case "not": return !evaluate(expression.value, context);
    case "and": return evaluate(expression.left, context) && evaluate(expression.right, context);
    case "or": return evaluate(expression.left, context) || evaluate(expression.right, context);
    case "equal":
    case "not_equal": {
      const left = valueOf(expression.left, context);
      const right = valueOf(expression.right, context);
      if (left === undefined || right === undefined || typeof left !== typeof right) return false;
      const equal = left === right;
      return expression.kind === "equal" ? equal : !equal;
    }
    case "literal": return expression.value === true;
    case "variable": return context[expression.name] === true;
  }
}

export function keymapSpecificity(when: string | null): number | null {
  return when === null ? 0 : parse(when)?.terms ?? null;
}

export function matchesKeymapWhen(when: string | null, context: KeymapFocusContext): boolean {
  if (when === null) return true;
  const parsed = parse(when);
  return parsed ? evaluate(parsed.expression, context) : false;
}
