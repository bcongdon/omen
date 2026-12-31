; Scopes, definitions and references for local names.

[
  (source_file)
  (block)
  (function_item)
  (policy_item)
  (sensor_item)
  (lambda_expression)
  (match_arm)
] @local.scope

(parameter name: (identifier) @local.definition.parameter)
(lambda_parameters (identifier) @local.definition.parameter)
(binding_pattern (identifier) @local.definition.var)
(field_binding (identifier) @local.definition.var)
(let_item name: (identifier) @local.definition.var)
(group_member name: (identifier) @local.definition.var)

(identifier) @local.reference
