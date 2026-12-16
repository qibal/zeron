local Open = require("@app/screens/chat/links/open")
local ToolDetail = require("@ds/tool_detail")

return ui.component(function(props: { data: any }): Node
	local data = props.data
	local selected = ui.use_state(nil :: string?)
	local files = {} :: { Node }
	for _, entry in data.edits do
		local file = entry
		table.insert(files, ui.column {
			w_full = true,
			ui.row {
				w_full = true,
				gap = "$space.2",
				items = "center",
				ui.button {
					label = file.path,
					grow = 1,
					min_w = 0,
					on_click = function()
						Open.open(file.path, data.ctx, nil, "tool")
					end,
				},
				ui.text { if file.added then "+" .. tostring(file.added) else "", color = "$success" },
				ui.text { if file.removed then "-" .. tostring(file.removed) else "", color = "$danger" },
			},
			if file.patches and #file.patches > 0 then ui.button {
				label = ui.t("panel.tab.turn_edit_diff"),
				self = "start",
				on_click = function()
					selected:set(if selected:peek() == file.path then nil else file.path)
				end,
			} else nil,
			ui.presence(function(): string?
				return if selected:get() == file.path then file.path else nil
			end, function(): Node
				local patches = {} :: { Node }
				for _, patch in file.patches or {} do
					local tool = patch
					table.insert(patches, ToolDetail.ToolDetail { tool = function() return tool end, embedded = true })
				end
				return ui.column { w_full = true, gap = "$space.2", table.unpack(patches) }
			end),
		})
	end
	return ui.scroll {
		w_full = true,
		grow = 1,
		min_h = 0,
		scrollbar = true,
		ui.column { w_full = true, p = "$space.3", gap = "$space.2", table.unpack(files) },
	}
end)
