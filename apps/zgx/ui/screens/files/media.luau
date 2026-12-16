local api = require("@app/screens/files/api")
local browser = require("@app/screens/panel/browser_api")

local M = {}
local STREAMED = {
	mp3 = true, wav = true, flac = true, m4a = true, aac = true, ogg = true, opus = true,
	mp4 = true, m4v = true, webm = true, mov = true,
	bmp = true, avif = true, ico = true,
}
local RASTER = { png = true, jpg = true, jpeg = true, gif = true, webp = true }

local function ext(path: string): string
	return string.lower(string.match(path, "%.([^%.\\/]+)$") or "")
end

function M.supports(path: string, raster: boolean?): boolean
	local suffix = ext(path)
	return STREAMED[suffix] == true or (raster == true and RASTER[suffix] == true)
end

M.Player = ui.component(function(props: { id: string, target: api.Target, path: string }): Node
	local web = browser.web("file-media:" .. props.id, { profile = "ephemeral" })
	local token: string? = nil
	local alive = true
	local error_message = ui.use_state(nil :: string?)
	local ready = ui.use_state(false)

	local function close(value: string)
		api.close_media(value):after(function() end, function() end)
	end

	ui.on_cleanup(function()
		alive = false
		web:close()
		if token then
			close(token)
		end
	end)
	ui.after(0, function()
		if not alive then
			return
		end
		api.open_media(props.target, props.path):after(function(result: any)
			local lease = result.token
			local url = result.url
			if type(lease) ~= "string" then
				if alive then
					error_message:set(ui.t("panel.host_file.media_failed"):get())
				end
				return
			end
			if not alive or type(url) ~= "string" or not string.match(url, "^http://127%.0%.0%.1:%d+/[%x%-]+$") then
				close(lease)
				if alive then
					error_message:set(ui.t("panel.host_file.media_failed"):get())
				end
				return
			end
			token = lease
			web:load(url)
			ready:set(true)
		end, function(err: any)
			if alive then
				local reason = if type(err) == "table" then err.message else err
				error_message:set(tostring(reason))
			end
		end)
	end)

	return ui.presence(function(): string
		return if error_message:get() then "error" elseif ready:get() then "player" else "loading"
	end, function(state: string): Node
		if state == "player" then
			return browser.view {
				id = "file-media-" .. props.id,
				web = web,
				w_full = true,
				grow = 1,
				min_h = 0,
				on_error = function(_url: string, why: string)
					error_message:set(why)
				end,
			}
		end
		return ui.column {
			w_full = true,
			grow = 1,
			items = "center",
			justify = "center",
			p = "$space.4",
			ui.text { if state == "error" then (error_message:peek() or "") else ui.t("panel.host_file.media_loading"), color = "$text.tertiary" },
		}
	end, { w_full = true, grow = 1, min_h = 0 })
end)

return M
