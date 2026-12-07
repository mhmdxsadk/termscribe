# Changelog

## [0.5.5](https://github.com/mhmdxsadk/termscribe/compare/v0.5.4...v0.5.5) (2026-12-07)


### Bug Fixes

* **ssh:** record commands typed inside su - on a bash remote ([#20](https://github.com/mhmdxsadk/termscribe/issues/20)) ([b05e168](https://github.com/mhmdxsadk/termscribe/commit/b05e1686541694fcc2d6f3c674aa619ec6ca0c1f))

## [0.5.4](https://github.com/mhmdxsadk/termscribe/compare/v0.5.3...v0.5.4) (2026-12-06)


### Bug Fixes

* **ssh:** record commands typed inside su on a bash remote ([#18](https://github.com/mhmdxsadk/termscribe/issues/18)) ([3ee63ce](https://github.com/mhmdxsadk/termscribe/commit/3ee63ce04d2c304b59de72a035c52c7a765c0107))

## [0.5.3](https://github.com/mhmdxsadk/termscribe/compare/v0.5.2...v0.5.3) (2026-11-17)


### Bug Fixes

* **clean:** keep only the last state of output redrawn with cursor-up ([379a9aa](https://github.com/mhmdxsadk/termscribe/commit/379a9aa7ec1170de9cc470bfdd69a7383e446c84))
* **clean:** keep only the last state of output redrawn with cursor-up ([6489ab8](https://github.com/mhmdxsadk/termscribe/commit/6489ab855ea745a15662a7748b6edd65809757aa))

## [0.5.2](https://github.com/mhmdxsadk/termscribe/compare/v0.5.1...v0.5.2) (2026-11-16)


### Bug Fixes

* **ssh:** let Ghostty send Cmd+K to a remote prompt ([#14](https://github.com/mhmdxsadk/termscribe/issues/14)) ([093342b](https://github.com/mhmdxsadk/termscribe/commit/093342b54df2f209b279bf280378a3fdc257d3ee))

## [0.5.1](https://github.com/mhmdxsadk/termscribe/compare/v0.5.0...v0.5.1) (2026-11-16)


### Bug Fixes

* **ssh:** copy only the remote session while connected ([#12](https://github.com/mhmdxsadk/termscribe/issues/12)) ([176a607](https://github.com/mhmdxsadk/termscribe/commit/176a607f1e21aafb1a7cdedbacef6397e22618a7))

## [0.5.0](https://github.com/mhmdxsadk/termscribe/compare/v0.4.0...v0.5.0) (2026-11-16)


### Features

* **ssh:** record bash on the remote machine ([#10](https://github.com/mhmdxsadk/termscribe/issues/10)) ([2293f75](https://github.com/mhmdxsadk/termscribe/commit/2293f75116cad185b7e05e8482b5c957686a9251))

## [0.4.0](https://github.com/mhmdxsadk/termscribe/compare/v0.3.1...v0.4.0) (2026-11-16)


### Features

* **ssh:** record commands run on another machine ([#8](https://github.com/mhmdxsadk/termscribe/issues/8)) ([d3222b1](https://github.com/mhmdxsadk/termscribe/commit/d3222b12deaf924aea4a919f6fdc715d7a101c11))

## [0.3.1](https://github.com/mhmdxsadk/termscribe/compare/v0.3.0...v0.3.1) (2026-11-12)


### Bug Fixes

* **shell:** record lines zsh rejects ([8f75e2e](https://github.com/mhmdxsadk/termscribe/commit/8f75e2e607a0e0de36713d71f7ac8fdbeb2bda08))

## [0.3.0](https://github.com/mhmdxsadk/termscribe/compare/v0.2.3...v0.3.0) (2026-11-08)


### Bug Fixes

* **shell:** keep zsh history in the user's own HISTFILE ([12921da](https://github.com/mhmdxsadk/termscribe/commit/12921dabecbee88259ab61557973cf4c6a074d27))

## [0.2.3](https://github.com/mhmdxsadk/termscribe/compare/v0.2.2...v0.2.3) (2026-11-05)


### Bug Fixes

* **setup:** skip the empty line after an empty last line ([dea8bd1](https://github.com/mhmdxsadk/termscribe/commit/dea8bd18c0e2a59d03d6e55bb241a6b8c0b0d497))

## [0.2.2](https://github.com/mhmdxsadk/termscribe/compare/v0.2.1...v0.2.2) (2026-11-05)


### Features

* **setup:** write one termscribe block to the config ([0b26e0b](https://github.com/mhmdxsadk/termscribe/commit/0b26e0b5791f0de043e7439fa9e5c5f6e41e2004))


### Bug Fixes

* **copy:** keep empty calls in the history ([861688b](https://github.com/mhmdxsadk/termscribe/commit/861688b4653712913166d18aee82035448ccf5d1))

## [0.2.1](https://github.com/mhmdxsadk/termscribe/compare/v0.2.0...v0.2.1) (2026-11-05)


### Features

* **setup:** bind the copy shortcut in the Ghostty config ([46cac33](https://github.com/mhmdxsadk/termscribe/commit/46cac3314e25abe1f68fc747cc00d9ff6a2b7b4a))

## [0.2.0](https://github.com/mhmdxsadk/termscribe/compare/v0.1.0...v0.2.0) (2026-11-05)


### Features

* start the relay from the terminal ([fed9d17](https://github.com/mhmdxsadk/termscribe/commit/fed9d17a81b0caf6d0cfbe61a5a707671179412e))


### Bug Fixes

* **doctor:** explain a relay from an older version ([1bc8584](https://github.com/mhmdxsadk/termscribe/commit/1bc8584f5d67aad2267c0ab132bbba9b920a5b7e))

## [0.1.0](https://github.com/mhmdxsadk/termscribe/compare/termscribe-v0.1.0...termscribe-v0.1.0) (2026-11-03)


### Features

* add zsh transcript relay ([2ad9513](https://github.com/mhmdxsadk/termscribe/commit/2ad95132ffcaa8f68664855efb03806f5f31b521))
* **cli:** add setup, remove and doctor commands ([74d7ba1](https://github.com/mhmdxsadk/termscribe/commit/74d7ba1996b6bbb6d0ed0aad46879f3a0b4759d2))
