(function_item
  "fn" @context
  name: (_) @name) @item

(policy_item
  "policy" @context
  name: (_) @name) @item

(sensor_item
  "sensor" @context
  name: (_) @name) @item

(credal_item
  "credal" @context
  name: (_) @name) @item

(struct_item
  "struct" @context
  name: (_) @name) @item

(enum_item
  "enum" @context
  name: (_) @name) @item

(type_item
  "type" @context
  name: (_) @name) @item

(unit_item
  "unit" @context
  name: (_) @name) @item

(data_item
  "data" @context
  name: (_) @name) @item

(let_item
  "let" @context
  name: (_) @name) @item

(group_item
  standing: _ @context
  source: (string) @name) @item

(group_member
  "let" @context
  name: (_) @name) @item

(report_item
  "report" @context
  name: (_) @name) @item

(check_item
  "check" @context
  mode: (check_mode) @context
  name: (_) @name) @item
