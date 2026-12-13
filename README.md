# ERB to EPP Converter

A CLI/web tool written in rust that converts embedded ruby (.erb) templates into embedded puppet (.epp) compatible syntax by:
 - Replacing @ with $ inside template tags
 - Converting if, unless, elsif, else, and end into proper .epp blocks with curly brackets
 - Converting simple .each loops into proper .epp
 - Converting complex .each loops that iterate through possibly empty hashes or arrays (with || {}) by adding an if
 - Converting if, unless, elsif, else, end and .each statements inside tags that span multiple lines
 - Preserving optional whitespace trimmers (<%- and -%>)
 - Leaving @ outside tags (like in email addresses) unchanged
 - Converting versioncmp fn into proper .epp
 - Converting `not expr` into `!(expr)`
 - Converting `&&` and `||` in if, unless and elsif conditions into `and` and `or` (`||` used to pick a default value, like `@a || 'x'`, is left unchanged)
 - Converting `.is_a?(Hash)` type checks (Hash, Array, String, Integer, Float, Numeric) into `=~ Hash`
 - Add missing $ to variables inside tags
 - Add missing $ to loop/block variables (like |key, value|) wherever they are used inside tags, e.g. in conditions or block bodies
 - Add parameter tags like <%- | Hash $hash | -%> to beginning of new epp file

### 🌐 Website (New)

#### https://erbtoepp.de

Or: Run this converter locally with WebAssembly.

1. Install dependencies and build the Wasm package to `pkg/`:
   ```bash
   cargo install wasm-pack
   wasm-pack build --target web
   ```
2. Start a local webserver:
   ```bash
   python3 -m http.server 8000
   # or
   ruby -run -e httpd . -p 8000
   ```
3. Open http://localhost:8000

(As of now, the Web Interface does not allow adding of parameter tags to the converted template)

### CLI Usage

```bash
#convert and print to stdout
./erb-to-epp input.erb
```
```bash
#convert and save to an output file
./erb-to-epp input.erb output.epp
```

### Example

input.erb
```erb
<%- if @name -%>
  Hello <%= @name %>
<% elsif @other_name %>
  Hello <%= @other_name %>
<%- else -%>
  No variable
<%- end -%>

<%- unless @name -%>
  No Name
<%- end -%>

<% @features.each do | f | %>
  <%= f %>
<% end %>
<%- @features.each do | f, g, h | -%>
  <%= f %><%= g['something'] %><%= h -%>
<% end %>

<%- @features.each do | key, value | -%>
<%- if key == 'port' -%>
  Port <%= value['number'] %>
<%- end -%>
<%- end -%>

<% if scope.function_versioncmp([@version, '1.0']) < 0 %>
  Do Something
<% end %>

<%- if not @vars['thing1'].is_a?(Hash) -%>
  Not a Hash
<%- end -%>

<%- if @name && (@version == '1.0' || !@other_name) -%>
  Name and Version
<%- end -%>

<%- (@vars['thing1']['thing2']['thing3'] || {}).each do | var | -%>
    Thing =<%= var['thing'] %>
<% end -%>

<%
  if @name
    @features.each do |f|
-%>
  Feature <%= f %>
<%
    end
  end
-%>

An Email: test@gmx.de
```
output.epp
```erb
<%- | Hash $features,
      String $name,
      String $other_name,
      Array $vars,
      String $version,
| -%>
<%- if $name { -%>
  Hello <%= $name %>
<% } elsif $other_name { %>
  Hello <%= $other_name %>
<%- } else { -%>
  No variable
<%- } -%>

<%- unless $name { -%>
  No Name
<%- } -%>

<% $features.each | $f | { %>
  <%= $f %>
<% } %>
<%- $features.each | $f, $g, $h | { -%>
  <%= $f %><%= $g['something'] %><%= $h -%>
<% } %>

<%- $features.each | $key, $value | { -%>
<%- if $key == 'port' { -%>
  Port <%= $value['number'] %>
<%- } -%>
<%- } -%>

<% if versioncmp($version, '1.0') < 0 { %>
  Do Something
<% } %>

<%- if !($vars['thing1'] =~ Hash) { -%>
  Not a Hash
<%- } -%>

<%- if $name and ($version == '1.0' or !$other_name) { -%>
  Name and Version
<%- } -%>

<%- if ('thing1' in $vars) and ('thing2' in $vars['thing1']) and ('thing3' in $vars['thing1']['thing2']) and ($vars['thing1']['thing2']['thing3'] =~ Collection) { -%>
<%- $vars['thing1']['thing2']['thing3'].each | $var | { -%>
    Thing =<%= $var['thing'] %>
<% } } -%>

<%
  if $name {
    $features.each | $f | {
-%>
  Feature <%= $f %>
<%
    }
  }
-%>

An Email: test@gmx.de
```

### ToDo

Most important first:

1. Convert `scope['mod::var']` and `scope.lookupvar('mod::var')` into `$mod::var` (or `$facts['fact']` for facts)
2. Convert `== nil` and `!= nil` into `== undef` and `!= undef` (currently gives the opposite result for undefined values)
3. Convert string interpolation `"a#{@x}b"` into `"a${x}b"`
4. Convert `Array(@x)` so that undefined values don't raise an error
5. Convert `.to_s` and `.to_i`
6. Convert `scope.call_function('x', [...])` into `x(...)`
7. Convert `.empty?` and `.nil?`
8. Convert `.sort_by { |k, v| k }.each do |k, v|`
9. Convert `if ... then`
10. Convert `.include?`, `.has_key?` and `.key?` into `in`
11. Convert `.map`, `.select`, `.reject` and `.collect`
12. Convert ternaries `c ? a : b` into `if c { a } else { b }`
13. Convert local variables `<% x = ... %>`
14. Convert `defined?(@x)`
15. Convert default values `@a || 'x'`
16. Convert trailing conditions `<%= 'x' if @a %>`
17. Convert conditions that continue on the next line after `&&` or `||`
18. Convert `.each { |x| ... }` loops with curly brackets
19. Convert `.kind_of?(Hash)` like `.is_a?(Hash)`
20. Convert `.each_with_index` and `.each_pair`
21. Convert `:undef` comparisons
22. Convert `case/when`, `for` and `next if`
23. Leave @ inside comments `<%# ... %>` unchanged

Bonus: Print a warning with the line number for ruby code that could not be converted
