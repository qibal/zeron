local api = require("@app/screens/files/api")
local browser = require("@app/screens/panel/browser_api")

local M = {}
local MIME = {
	wav = "audio/wav", mp3 = "audio/mpeg", m4a = "audio/mp4",
	aac = "audio/aac", ogg = "audio/ogg", opus = "audio/ogg",
	flac = "audio/flac", mp4 = "video/mp4", webm = "video/webm", mov = "video/quicktime",
}

local function mime_of(path: string): string?
	return MIME[string.lower(string.match(path, "%.([^%.\\/]+)$") or "")]
end

function M.supports(path: string): boolean
	return mime_of(path) ~= nil
end

local PAGE = [[<!doctype html>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; media-src blob:">
<style>
  body { margin: 0; color: #ddd; background: #202024; font: 14px system-ui; }
  main { padding: 16px; text-align: center; }
  audio, video { width: 100%; max-height: calc(100vh - 32px); }
</style>
<main id="preview">Loading media...</main>
<script>
  const preview = document.getElementById('preview');
  window.showMediaError = message => { preview.textContent = message; };
  window.showMedia = (mime, data) => {
    const player = document.createElement(mime.startsWith('audio/') ? 'audio' : 'video');
    player.controls = true;
    player.preload = 'metadata';
    player.addEventListener('error', () => {
      URL.revokeObjectURL(player.src);
      showMediaError('This file could not be played. Try opening it in your media player.');
    });
    const bytes = Uint8Array.from(atob(data), c => c.charCodeAt(0));
    player.src = URL.createObjectURL(new Blob([bytes], {type: mime}));
    preview.replaceChildren(player);
  };
  window.zgx.postMessage({ kind: 'media-ready' });
</script>]]

M.Player = ui.component(function(props: { id: string, target: api.Target, path: string }): Node
	local web = browser.web("media-preview:" .. props.id, { profile = "ephemeral" })
	local started = false
	local alive = true
	ui.on_cleanup(function()
		alive = false
		web:close()
	end)
	return browser.view {
		web = web,
		html = PAGE,
		w_full = true,
		grow = 1,
		min_h = 0,
		on_message = function(message: any, _origin: string, main_frame: boolean)
			if not main_frame or started or type(message) ~= "table" or message.kind ~= "media-ready" then
				return
			end
			started = true
			local mime = mime_of(props.path)
			api.read_bytes(props.target, props.path, true):after(function(file: any)
				if not alive then
					return
				end
				local data = file.base64
				if not mime or type(data) ~= "string" or string.find(data, "[^%w+/=]") then
					web:run("showMediaError('The media preview could not read this file.');")
					return
				end
				web:run("showMedia('" .. mime .. "','" .. data .. "');")
			end, function(reason: any)
				if alive then
					local code = if type(reason) == "table" then reason.message else reason
					if code == "too_large" then
						web:run("showMediaError('Preview supports media up to 10 MiB. Open this file in your media player.');")
					else
						web:run("showMediaError('The media preview could not read this file.');")
					end
				end
			end)
		end,
	}
end)

return M
