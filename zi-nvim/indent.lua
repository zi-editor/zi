-- Sets up the current buffer for a test case: `ZiSetBuffer(nil)` for the plain buffer most
-- tests use, or `ZiSetBuffer(lang, shiftwidth, tabstop, expandtab)` for one that nvim-treesitter
-- indents with zi's grammar and indent query for `lang`.

local loaded = {}

local function read(path)
  local file = assert(io.open(path))
  local text = file:read('*a')
  file:close()
  return text
end

local function load_language(lang)
  if loaded[lang] then
    return
  end
  -- nvim ships parsers for some languages (c, lua, ...). Load zi's before anything loads those.
  assert(not vim._ts_has_language(lang), 'nvim already loaded a ' .. lang .. ' parser')
  local parser_dir = assert(vim.env.ZI_NVIM_PARSER_DIR, 'ZI_NVIM_PARSER_DIR must be set')
  assert(vim.treesitter.language.add(lang, { path = parser_dir .. '/' .. lang .. '.so' }))

  local indents
  if lang == 'python' then
    -- zi's python query has its #lua-match? patterns rewritten as #match? regexes, which nvim
    -- would read as vim regexes. Use nvim-treesitter's own file, which is the same otherwise.
    local path = vim.api.nvim_get_runtime_file('runtime/queries/python/indents.scm', false)[1]
    indents = read(assert(path, 'nvim-treesitter must be on the runtimepath'))
  else
    local grammar_dir = assert(vim.env.ZI_GRAMMAR_DIR, 'ZI_GRAMMAR_DIR must be set')
    indents = read(grammar_dir .. '/' .. lang .. '/indents.scm')
  end
  vim.treesitter.query.set(lang, 'indents', indents)
  -- zi parses no injections, so nvim's indent should not come from an injected tree either.
  vim.treesitter.query.set(lang, 'injections', '')
  loaded[lang] = true
end

function _G.ZiSetBuffer(lang, shiftwidth, tabstop, expandtab)
  if lang == nil then
    vim.cmd('setlocal filetype= indentexpr& indentkeys& shiftwidth& tabstop& expandtab&')
    return
  end
  load_language(lang)
  local bo = vim.bo
  bo.filetype = lang
  bo.shiftwidth = shiftwidth
  bo.tabstop = tabstop
  bo.expandtab = expandtab
  bo.indentexpr = "v:lua.require'nvim-treesitter'.indentexpr()"
  -- Only reindent when opening a line, which is all zi does.
  bo.indentkeys = 'o,O'
end
