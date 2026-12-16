local ds = require("@ds")
local api = require("@app/screens/files/api")

return ui.component(function(props: {
	read: State<api.Directory?>,
	folder: State<string>,
	back: () -> (),
	can_back: () -> boolean,
	open_dir: (string) -> (),
	open_file: (string) -> (),
}): Node
	local entries = ui.computed(function()
		local listing = props.read:get()
		return if listing then listing.entries else {}
	end)
	return ui.column {
		w_full = true,
		grow = 1,
		min_h = 0,
		ui.row {
			w_full = true,
			p = "$space.2",
			gap = "$space.2",
			items = "center",
			ui.show(props.can_back, ds.Button {
				ui.t("panel.host_file.directory_back"),
				tone = "ghost",
				size = "sm",
				on_click = props.back,
			}),
			ui.text { function(): string return props.folder:get() end, literal = true, min_w = 0, grow = 1, color = "$text.secondary" },
		},
		ui.scroll {
			w_full = true,
			grow = 1,
			min_h = 0,
			scrollbar = true,
			ui.each(entries, function(entry): Node
				return ds.Button {
					(if entry.directory then "▸ " else "") .. entry.name,
					tone = "ghost",
					size = "sm",
					w_full = true,
					on_click = function()
						local parent = string.gsub(props.folder:peek(), "[/\\]+$", "")
						local path = parent .. "/" .. entry.name
						if entry.directory then
							props.open_dir(path)
						else
							props.open_file(path)
						end
					end,
				}
			end, { key = function(entry): string return entry.name end, w_full = true }),
			ui.show(function(): boolean
				local listing = props.read:get()
				return listing ~= nil and #listing.entries == 0
			end, ui.text { ui.t("panel.host_file.directory_empty"), color = "$text.tertiary", p = "$space.3" }),
			ui.show(function(): boolean
				local listing = props.read:get()
				return listing ~= nil and listing.truncated
			end, ui.text { ui.t("panel.host_file.directory_truncated"), color = "$text.tertiary", p = "$space.3" }),
		},
	}
end)
