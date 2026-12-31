/**
 * @file Omen grammar for Tree-sitter.
 *
 * The compiler's parser (crates/omen-syntax/src/parser.rs) is the authority.
 * This grammar follows it closely enough for editing. Known differences are
 * listed in editors/README.md. There is no external scanner.
 */

/// <reference types="tree-sitter-cli/dsl" />
// @ts-check

const PREC = {
  lambda: -1,
  or: 1,
  and: 2,
  compare: 3,
  add: 4,
  multiply: 5,
  unary: 6,
  postfix: 7,
  block_lambda: 8,
};

const commaSep1 = (rule) => seq(rule, repeat(seq(',', rule)), optional(','));
const commaSep = (rule) => optional(commaSep1(rule));

module.exports = grammar({
  name: 'omen',

  extras: ($) => [/[ \t\r\n]/, $.comment],

  word: ($) => $.identifier,

  // `global` mirrors RESERVED in parser.rs, plus `_`. `none` is for names
  // after a dot, where the compiler accepts any word.
  reserved: {
    global: (_) => [
      'true', 'false', 'if', 'else', 'match', 'let', 'decide', 'update', 'belief', '_',
    ],
    none: (_) => [],
  },

  supertypes: ($) => [$._item],

  conflicts: ($) => [
    // A lowercase name may start `mod.Upper`, or be a value.
    [$._name, $._primary],
    // `Upper {` is a record literal only when `field:` or `..` follows.
    [$._constructor_name, $._primary],
  ],

  rules: {
    source_file: ($) => repeat($._item),

    comment: (_) => token(seq('//', /[^\n]*/)),

    // ---- items --------------------------------------------------------

    _item: ($) => choice(
      $.import_item,
      $.data_item,
      $.let_item,
      $.type_item,
      $.unit_item,
      $.struct_item,
      $.enum_item,
      $.function_item,
      $.policy_item,
      $.sensor_item,
      $.credal_item,
      $.group_item,
      $.require_item,
      $.provide_item,
      $.report_item,
      $.xray_item,
      $.check_item,
      $.reject_item,
    ),

    import_item: ($) => seq(
      'import', field('path', $.string), 'as', field('alias', $._name), ';',
    ),

    data_item: ($) => seq(
      optional('pub'),
      'data', field('name', $._name), ':', field('type', $.type), ';',
    ),

    let_item: ($) => seq(
      optional('pub'),
      'let', field('name', $._name),
      optional(seq(':', field('type', $.type))),
      '=', field('value', $._expression), ';',
    ),

    type_item: ($) => seq(
      optional('pub'),
      'type', field('name', $.upper_identifier),
      optional(field('parameters', $.type_parameters)),
      '=', field('type', $.type),
      optional(seq('where', field('predicate', $._expression))),
      ';',
    ),

    type_parameters: ($) => seq('<', commaSep1($.upper_identifier), '>'),

    unit_item: ($) => seq(
      optional('pub'),
      'unit', field('name', $._name),
      optional(seq('=', field('value', $._unit_expression))),
      ';',
    ),

    _unit_expression: ($) => choice($._unit_factor, $.unit_product),

    unit_product: ($) => prec.left(seq(
      $._unit_expression, field('operator', choice('*', '/')), $._unit_factor,
    )),

    _unit_factor: ($) => choice(
      alias($._path, $.unit_name),
      $.number,
      seq('(', $._unit_expression, ')'),
    ),

    struct_item: ($) => seq(
      optional('pub'),
      optional(field('usage', choice('linear', 'affine'))),
      'struct', field('name', $.upper_identifier),
      field('body', $.field_list),
    ),

    field_list: ($) => seq('{', commaSep($.field_declaration), '}'),

    field_declaration: ($) => seq(
      field('name', $._name), ':', field('type', $.type),
    ),

    enum_item: ($) => seq(
      optional('pub'),
      'enum', field('name', $.upper_identifier),
      field('body', $.variant_list),
    ),

    variant_list: ($) => seq('{', commaSep1($.variant), '}'),

    variant: ($) => seq(
      field('name', $.upper_identifier),
      optional(seq('(', commaSep1($.type), ')')),
    ),

    function_item: ($) => seq(
      optional('pub'),
      optional('stochastic'),
      'fn', field('name', $._name),
      field('parameters', $.parameters),
      '->', field('return_type', $.type),
      optional($.introduces_clause),
      optional($.needs_clause),
      field('body', $.block),
    ),

    parameters: ($) => seq('(', commaSep(alias($.field_declaration, $.parameter)), ')'),

    introduces_clause: ($) => seq('introduces', '{', commaSep($.provenance_kind), '}'),

    provenance_kind: ($) => $._name,

    needs_clause: ($) => seq('needs', '{', commaSep($.type), '}'),

    policy_item: ($) => seq(
      optional('pub'),
      'policy', field('name', $.upper_identifier),
      field('parameters', alias($.view_parameters, $.parameters)),
      '->', field('return_type', $.type),
      field('body', $.block),
    ),

    view_parameters: ($) => seq(
      '(', alias($.field_declaration, $.parameter), optional(','), ')',
    ),

    sensor_item: ($) => seq(
      optional('pub'),
      'sensor', field('name', $._name),
      field('parameters', alias($.view_parameters, $.parameters)),
      '->', field('return_type', $.type),
      'because', field('rationale', $.string),
      field('body', $.block),
    ),

    credal_item: ($) => seq(
      optional('pub'),
      'credal', field('name', $._name),
      '(', commaSep1(field('axis', $._path)), ')',
      'because', field('rationale', $.string),
      field('body', $.bound_list),
    ),

    bound_list: ($) => seq('{', commaSep1($._expression), '}'),

    group_item: ($) => seq(
      field('standing', choice('facts', 'guesses', 'preferences')),
      field('source', $.string),
      field('body', $.group_body),
    ),

    group_body: ($) => seq('{', repeat1($.group_member), '}'),

    group_member: ($) => seq(
      optional('pub'),
      'let', field('name', $._name),
      optional(seq(':', field('type', $.type))),
      '=', field('value', $._expression), ';',
    ),

    require_item: ($) => seq('require', field('condition', $._expression), ';'),

    provide_item: ($) => seq(
      'provide', field('hook', $._path), '=', field('value', $._expression), ';',
    ),

    report_item: ($) => seq(
      'report', field('name', $._name), '=', field('value', $._expression), ';',
    ),

    xray_item: ($) => seq('xray', field('report', $._name), ';'),

    check_item: ($) => seq(
      'check', field('mode', $.check_mode), field('name', $._name), field('body', $.block),
    ),

    check_mode: (_) => choice('exact', 'always', 'possible', 'estimate'),

    reject_item: ($) => seq('reject', field('code', $.string), field('body', $.block)),

    // ---- names --------------------------------------------------------

    // Keywords are lowercase, so they are extracted from `identifier` only.
    identifier: (_) => /[a-z_][A-Za-z0-9_]*/,
    upper_identifier: (_) => /[A-Z][A-Za-z0-9_]*/,

    _name: ($) => choice($.identifier, $.upper_identifier),

    // Any word, as after a dot.
    _member: ($) => choice(
      alias(reserved('none', $.identifier), $.identifier),
      $.upper_identifier,
    ),

    // A dotted name is read whole before any postfix syntax.
    _path: ($) => choice(prec(-1, $._name), $.qualified_name),

    qualified_name: ($) => prec.right(seq($._name, repeat1(seq('.', $._member)))),

    // A qualified name that ends in an uppercase segment.
    scoped_name: ($) => seq(
      repeat1(seq($._name, '.')),
      $.upper_identifier,
    ),

    // ---- types --------------------------------------------------------

    type: ($) => prec.right(seq(
      field('name', $._path),
      optional($.type_arguments),
      repeat($.unit_factor),
      optional(seq('@', field('epoch', $._epoch))),
      optional($.provenance_set),
    )),

    type_arguments: ($) => seq(
      '<', commaSep1(choice($.type, $.number, $.reciprocal_unit)), '>',
    ),

    reciprocal_unit: ($) => seq($.number, repeat1($.unit_factor)),

    unit_factor: ($) => seq(field('operator', choice('*', '/')), field('unit', $._path)),

    // `/ {Fact, Guess}` is a provenance contract, not a unit quotient.
    provenance_set: ($) => seq('/', '{', commaSep1($.provenance_kind), '}'),

    _epoch: ($) => choice($._path, $.parenthesized_expression, $.unit_value, $.number, $.string),

    // ---- blocks and patterns ------------------------------------------

    block: ($) => seq('{', repeat($.let_statement), field('result', $._expression), '}'),

    let_statement: ($) => seq(
      'let', field('pattern', $._pattern),
      optional(seq(':', field('type', $.type))),
      '=', field('value', $._expression), ';',
    ),

    _pattern: ($) => choice(
      $.binding_pattern,
      $.wildcard_pattern,
      $.constructor_pattern,
      $.record_pattern,
      $.unit_pattern,
      $.parenthesized_pattern,
      $.tuple_pattern,
    ),

    binding_pattern: ($) => $.identifier,
    wildcard_pattern: (_) => '_',
    unit_pattern: (_) => seq('(', ')'),
    parenthesized_pattern: ($) => seq('(', $._pattern, ')'),
    tuple_pattern: ($) => seq(
      '(', $._pattern, ',', commaSep($._pattern), ')',
    ),

    _constructor_name: ($) => choice(
      $.upper_identifier,
      alias($.scoped_name, $.qualified_name),
    ),

    constructor_pattern: ($) => seq(
      field('name', $._constructor_name),
      optional(seq('(', commaSep1($._pattern), ')')),
    ),

    record_pattern: ($) => seq(
      field('name', $._constructor_name),
      '{', commaSep1(alias($._name, $.field_binding)), '}',
    ),

    // ---- expressions --------------------------------------------------

    // Comparisons take operands, never other comparisons, so they cannot chain.
    _expression: ($) => choice(
      $._operand,
      alias($.comparison_expression, $.binary_expression),
      alias($.logical_expression, $.binary_expression),
    ),

    _operand: ($) => choice(
      $._primary,
      $.number,
      $.unary_expression,
      alias($.arithmetic_expression, $.binary_expression),
    ),

    logical_expression: ($) => choice(
      ...[['||', PREC.or], ['&&', PREC.and]].map(([operator, level]) =>
        prec.left(level, seq(
          field('left', $._expression),
          field('operator', operator),
          field('right', $._expression),
        ))),
    ),

    comparison_expression: ($) => prec.left(PREC.compare, seq(
      field('left', $._operand),
      field('operator', choice('<', '<=', '>', '>=', '==', '!=')),
      field('right', $._operand),
    )),

    arithmetic_expression: ($) => choice(
      ...[
        [choice('+', '-'), PREC.add],
        [choice('*', '/'), PREC.multiply],
      ].map(([operator, level]) =>
        prec.left(/** @type {number} */ (level), seq(
          field('left', $._operand),
          field('operator', /** @type {RuleOrLiteral} */ (operator)),
          field('right', $._operand),
        ))),
    ),

    unary_expression: ($) => prec(PREC.unary, seq(
      field('operator', choice('!', '-')), field('operand', $._operand),
    )),

    // Everything postfix syntax may follow. A bare number is not here: `5 .USD`
    // is an error, and a touching dot makes a unit value.
    _primary: ($) => choice(
      $.identifier,
      $.upper_identifier,
      $.unit_value,
      $.string,
      $.boolean,
      $.unit,
      $.hole,
      $.parenthesized_expression,
      $.tuple_expression,
      $.list_expression,
      $.record_expression,
      $.block,
      $.lambda_expression,
      $.if_expression,
      $.match_expression,
      $.decide_expression,
      $.update_expression,
      $.belief_expression,
      $.call_expression,
      $.index_expression,
      $.field_expression,
    ),

    call_expression: ($) => prec(PREC.postfix, seq(
      field('function', choice($._primary, $.number)),
      field('arguments', $.arguments),
    )),

    arguments: ($) => seq('(', commaSep($._expression), ')'),

    index_expression: ($) => prec(PREC.postfix, seq(
      field('value', choice($._primary, $.number)),
      '[', field('index', $._expression), ']',
    )),

    field_expression: ($) => prec(PREC.postfix, seq(
      field('value', $._primary), '.', field('field', $._member),
    )),

    number: (_) => /[0-9]+(\.[0-9]+)?/,

    // `1000.USD`, `5.energy.MWh`. The dot and the unit touch the number.
    unit_value: ($) => seq(
      field('value', $.number),
      token.immediate('.'),
      field('unit', $.unit_suffix),
    ),

    unit_suffix: ($) => prec.right(seq(
      alias($._unit_word, $.unit_name),
      optional(seq(token.immediate('.'), alias($._unit_word, $.unit_name))),
    )),

    _unit_word: (_) => token.immediate(/[A-Za-z_][A-Za-z0-9_]*/),

    boolean: (_) => choice('true', 'false'),
    unit: (_) => seq('(', ')'),
    hole: (_) => '?',

    string: ($) => seq(
      '"',
      repeat(choice(
        token.immediate(prec(1, /[^"\\\x00-\x1f]+/)),
        $.escape_sequence,
      )),
      token.immediate('"'),
    ),

    escape_sequence: (_) => token.immediate(/\\(["\\/bfnrt]|u[0-9a-fA-F]{4})/),

    parenthesized_expression: ($) => seq('(', $._expression, ')'),

    tuple_expression: ($) => seq('(', $._expression, ',', commaSep($._expression), ')'),

    list_expression: ($) => seq('[', commaSep($._expression), ']'),

    record_expression: ($) => prec.dynamic(1, seq(
      field('name', $._constructor_name),
      field('body', $.record_body),
    )),

    record_body: ($) => seq(
      '{',
      optional(seq($.record_base, ',')),
      commaSep1($.field_initializer),
      '}',
    ),

    record_base: ($) => seq('..', $._expression),

    field_initializer: ($) => seq(
      field('name', $._name), ':', field('value', $._expression),
    ),

    // A block body ends the lambda. Any other body runs as far as it can.
    lambda_expression: ($) => choice(
      prec(PREC.block_lambda, seq(
        field('parameters', $.lambda_parameters), field('body', $.block),
      )),
      prec.right(PREC.lambda, seq(
        field('parameters', $.lambda_parameters), field('body', $._expression),
      )),
    ),

    lambda_parameters: ($) => seq(
      '|', commaSep1(choice($._name, $.wildcard_pattern)), '|',
    ),

    if_expression: ($) => seq(
      'if', field('condition', $._expression),
      field('consequence', $.block),
      'else', field('alternative', choice($.block, $.if_expression)),
    ),

    match_expression: ($) => seq(
      'match', field('value', $._expression), field('body', $.match_body),
    ),

    match_body: ($) => seq('{', commaSep1($.match_arm), '}'),

    match_arm: ($) => seq(
      field('pattern', $._pattern), '=>', field('value', $._expression),
    ),

    decide_expression: ($) => seq(
      'decide', '@',
      field('epoch', choice($._path, $.parenthesized_expression)),
      field('policy', alias($._path, $.policy_name)),
      '(', field('view', $._expression), optional(','), ')',
    ),

    update_expression: ($) => prec.right(PREC.postfix + 1, seq(
      'update', field('prior', $._path),
      'from', field('log', $._path),
      'using', field('likelihood', alias($._path, $.likelihood)),
      optional(seq('(', field('variance', $._expression), optional(','), ')')),
    )),

    belief_expression: ($) => seq(
      'belief', '(', field('value', $._expression),
      '|', '@', field('epoch', $._expression), optional(','), ')',
    ),
  },
});
