//! Signing in, registering, and an admin's forms for other accounts.
use super::Page;
use super::layout::Here;
use crate::db::Account;
use crate::js::encode_component;
use maud::{Html, html};

/// The sign-in page.
#[derive(Default)]
pub struct SignIn<'a> {
    pub message: Option<&'a str>,
    /// Whether single sign-on is on offer. The page then shows only to readers
    /// who asked for a password, or whose single sign-on failed.
    pub sso: bool,
    /// Where to go after signing in.
    pub redirect: Option<&'a str>,
}

fn message_or_welcome(message: Option<&str>) -> Html {
    html! {
        @if let Some(message) = message {
            div.register-error-message { (message) }
        } @else {
            div.register-message { "reddont is a self-hosted reddit client" }
        }
    }
}

fn input(name: &str, label: &str, kind: &str) -> Html {
    html! {
        div.input-text {
            label for=(name) { (label) }
            input type=(kind) name=(name) required;
        }
    }
}

impl SignIn<'_> {
    pub fn page(&self, page: &Page) -> Html {
        let link = |href: &str| match self.redirect {
            Some(target) => format!("{href}?redirect={}", encode_component(target)),
            None => href.to_string(),
        };
        let body = html! {
            body {
                main #content {
                    h1 { "login" }
                    (message_or_welcome(self.message))
                    @if self.sso {
                        form action=(link("/auth/oidc/login")) method="get" {
                            div.submit-button { button type="submit" { "login with SSO" } }
                            p {
                                a href=(link("/login")) { "back to SSO login" }
                            }
                        }
                    }
                    form action=(link("/login")) method="post" {
                        (page.csrf_field())
                        (input("username", "username", "text"))
                        (input("password", "password", "password"))
                        div.submit-button { button type="submit" { "login" } }
                        div { p { "don't have an account?\u{a0}" a href="/register" { "register" } } }
                    }
                }
            }
        };
        page.document("login", html! {}, body)
    }
}

impl Page {
    /// `token` is the invite's. `is_disabled` keeps anyone without one from
    /// registering.
    pub fn register_page(&self, message: Option<&str>, token: Option<&str>, is_disabled: bool) -> Html {
        let action = token.map_or("/register".into(), |token| format!("/register?token={}", encode_component(token)));
        let body = html! {
            body {
                main #content {
                    h1 { "register" }
                    (message_or_welcome(message))
                    form action=(action) method="post" {
                        (self.csrf_field())
                        (input("username", "username", "text"))
                        (input("password", "password", "password"))
                        (input("confirm_password", "confirm password", "password"))
                        div.submit-button {
                            button type="submit" disabled[is_disabled] {
                                @if is_disabled { "register'nt :(" } @else { "register" }
                            }
                        }
                        div { p { "already have an account?\u{a0}" a href="/login" { "login" } } }
                    }
                }
            }
        };
        self.document("register", html! {}, body)
    }
}

/// An admin's form to edit or delete an account.
pub struct UserForm<'a> {
    pub account: &'a Account,
    pub deleting: bool,
    pub message: Option<&'a str>,
    /// Whether a proxy signs people in by username.
    pub remote_header_login: bool,
}

impl UserForm<'_> {
    pub fn page(&self, page: &Page) -> Html {
        let account = self.account;
        let heading = if self.deleting { "delete user" } else { "edit user" };
        let content = html! {
            div.hero {
                h1 { (heading) }
                @if let Some(message) = self.message {
                    p.dashboard-error-message role="alert" { (message) }
                }
                @if self.deleting {
                    p {
                        "Permanently delete " strong { (account.username) }
                        "? This removes their subscriptions, saved posts and comments, credentials, API key, and invites they created. This cannot be undone."
                    }
                    p.dashboard-help { "If they use single sign-on, also remove their access at the identity provider or proxy to prevent a new account being created." }
                    form action={ "/users/" (account.id) "/delete" } method="POST" {
                        (page.csrf_field())
                        button type="submit" { "Delete user" }
                    }
                } @else {
                    form action={ "/users/" (account.id) "/edit" } method="POST" {
                        (page.csrf_field())
                        fieldset.dashboard-fieldset {
                            legend { "account details" }
                            label for="user-username" { "Username" }
                            input #user-username type="text" name="username" value=(account.username) required autocomplete="off";
                            @if self.remote_header_login {
                                p.dashboard-help { "For proxy sign-in, keep this username in sync with the username sent by the proxy." }
                            }
                            label for="user-role" { "Role" }
                            select #user-role name="role" {
                                option value="user" selected[!account.is_admin] { "User" }
                                option value="admin" selected[account.is_admin] { "Administrator" }
                            }
                            p.dashboard-help { "Single sign-on can update this role from your identity provider or proxy groups." }
                            label for="user-password" { "New local password" }
                            input #user-password type="password" name="password" autocomplete="new-password" aria-describedby="user-password-help";
                            label for="user-confirm-password" { "Confirm new password" }
                            input #user-confirm-password type="password" name="confirm_password" autocomplete="new-password";
                            p #user-password-help.dashboard-help { "Leave both password fields blank to keep the current password. This does not change a single sign-on password." }
                        }
                        button type="submit" { "Save user" }
                    }
                }
                p { a href="/dashboard#users" { "Cancel" } }
            }
        };
        page.layout(heading, &Here::named("preferences", "/dashboard"), content)
    }
}
