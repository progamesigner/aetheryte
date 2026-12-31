# 0.7.0

- Play without Rosetta on macOS 27 or later. If your Mac has no Rosetta, the launcher picks the ARM64EC compatibility layer by itself the first time. Otherwise you can choose it in Settings. It is still experimental, and Rosetta stays the default on Macs that have it.
- Update Wine on macOS to 12.0-rc3, a release candidate. The launcher downloads it once, about 100 MB, before your next game, and the first start after that can take longer.
- Fix the Command and Option key settings on macOS, which could stay on after you turned them off.
