# Daemon Packaging (`aiep-swarm`)

## macOS (`launchd`)
```bash
cp deploy/com.aiep.swarm.plist ~/Library/LaunchAgents/
launchctl load -w ~/Library/LaunchAgents/com.aiep.swarm.plist
# Stop / unload:
launchctl unload -w ~/Library/LaunchAgents/com.aiep.swarm.plist
```

## Linux (`systemd --user`)
```bash
mkdir -p ~/.config/systemd/user
cp deploy/aiep-swarm.service ~/.config/systemd/user/
systemctl --user daemon-reload
systemctl --user enable --now aiep-swarm.service
```

## Emergency Kill-Switch
From any terminal:
```bash
swarm-host halt --reason "pause"
swarm-host resume
```
