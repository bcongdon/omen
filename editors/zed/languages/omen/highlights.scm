; Later patterns win, in Zed, Neovim and `tree-sitter highlight`.

; Names

(identifier) @variable

((upper_identifier) @type)

((upper_identifier) @constant
  (#match? @constant "^[A-Z][A-Z0-9_]+$"))

((identifier) @constant.builtin
  (#any-of? @constant.builtin "now" "latent" "hidden" "pi"))

((upper_identifier) @constant.builtin
  (#any-of? @constant.builtin "EULER"))

; Constructors

((upper_identifier) @constructor
  (#any-of? @constructor
    "Some" "None" "Reached" "Pending" "Mon" "Tue" "Wed" "Thu" "Fri" "Sat" "Sun"))

(variant name: (upper_identifier) @constructor)
(constructor_pattern name: (upper_identifier) @constructor)
(constructor_pattern name: (qualified_name (upper_identifier) @constructor))
(match_arm
  pattern: (constructor_pattern name: (upper_identifier) @constructor))

; Properties and bindings

(field_declaration name: (_) @property)
(field_initializer name: (_) @property)
(field_expression field: (_) @property)
(field_binding) @variable

(parameter name: (_) @variable.parameter)
(lambda_parameters (identifier) @variable.parameter)
(lambda_parameters (upper_identifier) @variable.parameter)

; Calls

(call_expression function: (identifier) @function.call)
(call_expression
  function: (field_expression field: (identifier) @function.call))

; Provenance and standing: the places where a model states an assumption.

(call_expression
  function: (identifier) @function.builtin
  (#any-of? @function.builtin "fact" "guess" "preference" "calibrated" "believe"))

(provenance_kind (_) @type.builtin)

; Declarations

(function_item name: (_) @function)
(sensor_item name: (_) @function)
(credal_item name: (_) @type)
(policy_item name: (upper_identifier) @function)
(decide_expression
  policy: (policy_name (upper_identifier) @function.call))
(decide_expression
  policy: (policy_name (qualified_name (upper_identifier) @function.call)))

; Types

(type name: (upper_identifier) @type)
(type name: (qualified_name (upper_identifier) @type))
(type name: (identifier) @type)
(unit_factor unit: (_) @type)
(unit_item name: (_) @type)
(unit_name) @type

(type name: (upper_identifier) @type.builtin
  (#any-of? @type.builtin
    "Unit" "Bool" "Int" "Rat" "Real" "String" "Date" "Days" "Weeks" "Weekday"
    "Prob" "Option" "List" "Map" "Vec" "Simplex" "Dist" "By" "Series" "Record"
    "Qty" "USD" "PreTax" "AfterTax" "RealUSD"))

; Literals

(comment) @comment
(string) @string
(escape_sequence) @string.escape
(number) @number
(boolean ["true" "false"] @boolean)
(unit) @constant.builtin
(hole) @punctuation.special
(wildcard_pattern) @variable

; Keywords

[
  "facts"
  "guesses"
  "preferences"
  "sensor"
  "credal"
  "require"
  "import"
  "pub"
  "data"
  "let"
  "type"
  "unit"
  "struct"
  "enum"
  "fn"
  "policy"
  "provide"
  "report"
  "xray"
  "check"
  "reject"
  "if"
  "else"
  "match"
  "decide"
  "update"
  "belief"
  "as"
  "where"
  "because"
  "from"
  "using"
  "introduces"
  "needs"
] @keyword

(struct_item usage: ["linear" "affine"] @keyword)
(function_item "stochastic" @keyword)
(check_mode ["exact" "always" "possible" "estimate"] @keyword)

; Operators and punctuation

[
  "+" "-" "*" "/" "!" "<" "<=" ">" ">=" "==" "!=" "&&" "||"
  "=" "->" "=>" "@" ".." "|"
] @operator

["(" ")" "[" "]" "{" "}"] @punctuation.bracket
(type_arguments ["<" ">"] @punctuation.bracket)
(type_parameters ["<" ">"] @punctuation.bracket)
(lambda_parameters "|" @punctuation.delimiter)
["," ";" ":" "."] @punctuation.delimiter
