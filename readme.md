<h1>
  <img src="./branding/reddont-64.png" alt="reddont logo" width="32" />
  reddont
</h1>

[![Since](https://img.shields.io/badge/since-12%2F08%2F2024-2563EB?style=flat-square&logo=github&logoColor=white)](https://github.com/voc0der/reddont)
[![Version](https://img.shields.io/docker/v/voc0der/reddont?sort=semver&style=flat-square&logo=docker)](https://hub.docker.com/r/voc0der/reddont/tags)
[![Build](https://img.shields.io/github/actions/workflow/status/voc0der/reddont/publish-docker.yml?branch=main&label=build&style=flat-square&logo=githubactions)](https://github.com/voc0der/reddont/actions/workflows/publish-docker.yml)
[![Coverage](https://img.shields.io/badge/coverage-100.00%25-brightgreen?style=flat-square&logo=javascript)](docs/development/coverage.md)
[![Issues](https://img.shields.io/github/issues/voc0der/reddont?style=flat-square&logo=github)](https://github.com/voc0der/reddont/issues)
[![Docker Pulls](https://img.shields.io/docker/pulls/voc0der/reddont?label=pulls&style=flat-square&logo=docker)](https://hub.docker.com/r/voc0der/reddont)
[![Image Size](https://img.shields.io/docker/image-size/voc0der/reddont?sort=date&label=size&style=flat-square&logo=docker)](https://hub.docker.com/r/voc0der/reddont)

Read Reddit from a web app you host yourself. It starts in read-only mode, with optional posting, voting, and replies using your own Reddit credential. The compact desktop layout draws inspiration from classic Reddit and RES, with a separate layout for phones. Follow communities, expand media inline, and browse threaded discussions with your own themes and reading preferences. Each person gets their own subscriptions, with invite-only accounts and optional single sign-on. JSON and Atom feeds connect your reading to other tools. See the [full feature list](https://voc0der.github.io/reddont/features/).

**[Documentation](https://voc0der.github.io/reddont/)** · [Quick start](https://voc0der.github.io/reddont/getting-started/quick-start/) · [Configuration](https://voc0der.github.io/reddont/reference/environment/) · [API reference](https://voc0der.github.io/reddont/reference/api/)

<hr>

<img src="./docs/assets/screenshots/readme-home.png" width="1000" alt="reddont in its night theme, with a community feed and an expanded landscape illustration">
<br>
<sub>More screenshots in the <a href="https://voc0der.github.io/reddont/gallery/">gallery</a>. Shown with fictional content.</sub>

## Setup

### Docker Compose

```sh
curl -fL https://raw.githubusercontent.com/voc0der/reddont/main/docker-compose.yaml -o docker-compose.yaml
docker compose up -d
```

> [!NOTE]
> Follow the [quick start](https://voc0der.github.io/reddont/getting-started/quick-start/) for configuration and first-time setup.

## Contributing

Issues and pull requests for bugs or improvements are welcome. Review the [development guide](https://voc0der.github.io/reddont/development/) before making changes. Release history is in the [changelog](CHANGELOG.md).