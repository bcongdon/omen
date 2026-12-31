; One file, two capture conventions. Zed reads @indent and @end.
; nvim-treesitter reads @indent.begin, @indent.end and @indent.branch.
; Each editor ignores the names it does not know.

[
  (block)
  (field_list)
  (variant_list)
  (bound_list)
  (group_body)
  (match_body)
  (record_body)
] @indent @indent.begin

[
  (parameters)
  (arguments)
  (list_expression)
  (parenthesized_expression)
  (tuple_expression)
] @indent @indent.begin

(_ "{" "}" @end @indent.end @indent.branch) @indent
(_ "(" ")" @end @indent.end @indent.branch) @indent
(_ "[" "]" @end @indent.end @indent.branch) @indent
