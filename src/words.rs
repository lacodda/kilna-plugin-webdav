//! What the plugin says, in the window's language: English, or Russian.

use crate::dav::Failure;

/// The language a call is answered in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Words {
    English,
    Russian,
}

impl Words {
    /// The language kilna names, or English when it names none the plugin
    /// speaks.
    pub fn of(language: Option<&str>) -> Self {
        match language {
            Some(tag) if tag.starts_with("ru") => Self::Russian,
            _ => Self::English,
        }
    }

    /// The settings a call cannot do without, left empty.
    pub fn unset(self, keys: &[&str]) -> String {
        let named = keys
            .iter()
            .map(|key| match (self, *key) {
                (Self::English, "address") => "the address",
                (Self::English, "user") => "the user name",
                (Self::English, _) => "the app password",
                (Self::Russian, "address") => "адрес",
                (Self::Russian, "user") => "имя пользователя",
                (Self::Russian, _) => "пароль приложения",
            })
            .collect::<Vec<_>>()
            .join(", ");
        match self {
            Self::English => {
                format!("The WebDAV plugin is not set up yet. In its settings, fill in: {named}.")
            }
            Self::Russian => {
                format!("Плагин WebDAV ещё не настроен. Заполните в его настройках: {named}.")
            }
        }
    }

    /// A failure of `command`, said so that a person knows what to do.
    pub fn failure(self, command: &str, host: &str, failure: &Failure) -> String {
        let (status, message) = match (self, failure) {
            (Self::English, Failure::Unreachable(cause)) => {
                return format!("{host} does not answer: {cause}");
            }
            (Self::Russian, Failure::Unreachable(cause)) => {
                return format!("{host} не отвечает: {cause}");
            }
            (Self::English, Failure::Elsewhere(to)) => {
                return format!(
                    "{host} sends to {to}. Write that address in the plugin's settings."
                );
            }
            (Self::Russian, Failure::Elsewhere(to)) => {
                return format!(
                    "{host} отсылает на {to}. Укажите этот адрес в настройках плагина."
                );
            }
            (Self::English, Failure::Unreadable) => {
                return format!(
                    "{host} answers, but not as a WebDAV server. Check the address in the plugin's settings."
                );
            }
            (Self::Russian, Failure::Unreadable) => {
                return format!(
                    "{host} отвечает, но не как сервер WebDAV. Проверьте адрес в настройках плагина."
                );
            }
            (_, Failure::Disk(cause)) => return self.failed(command, cause),
            (Self::English, Failure::NoParts) => {
                return self.failed(
                    command,
                    "the connection drops before the whole file is here",
                );
            }
            (Self::Russian, Failure::NoParts) => {
                return self.failed(command, "связь обрывается раньше, чем приходит весь файл");
            }
            (_, Failure::Refused { status, message }) => (*status, message.as_str()),
        };
        match (self, status) {
            (Self::English, 401) => format!(
                "{host} does not take the user name and the password. Many services want an app password, made in their own settings."
            ),
            (Self::Russian, 401) => format!(
                "{host} не принимает имя и пароль. Многим сервисам нужен пароль приложения - его создают в настройках самого сервиса."
            ),
            (Self::English, 405 | 501) => format!(
                "{host} knows no WebDAV at this address. Check it in the plugin's settings."
            ),
            (Self::Russian, 405 | 501) => format!(
                "По этому адресу {host} не понимает WebDAV. Проверьте его в настройках плагина."
            ),
            (Self::English, 507) => format!("{host} has no space left for the file."),
            (Self::Russian, 507) => format!("На {host} не осталось места для файла."),
            (Self::English, 413) => format!("{host} takes no file as large as this one."),
            (Self::Russian, 413) => format!("{host} не принимает такие большие файлы."),
            _ if message.is_empty() => self.failed(command, &format!("HTTP {status}")),
            _ => self.failed(command, &format!("HTTP {status}, {message}")),
        }
    }

    pub fn failed(self, command: &str, reason: &str) -> String {
        let step = self.step(command);
        match self {
            Self::English => format!("Could not {step}: {reason}"),
            Self::Russian => format!("Не удалось {step}: {reason}"),
        }
    }

    /// What a command does, for a failure of it.
    fn step(self, command: &str) -> &'static str {
        match (self, command) {
            (Self::English, "put") => "send the file",
            (Self::English, "get") => "bring the file back",
            (Self::English, "list") => "list the folder",
            (Self::English, "stat") => "find the file",
            (Self::English, "remove") => "delete the file",
            (Self::English, "move") => "move the file",
            (Self::English, "cancel") => "call the transfer off",
            (Self::English, _) => "tidy the folders",
            (Self::Russian, "put") => "отправить файл",
            (Self::Russian, "get") => "вернуть файл",
            (Self::Russian, "list") => "прочитать папку",
            (Self::Russian, "stat") => "найти файл",
            (Self::Russian, "remove") => "удалить файл",
            (Self::Russian, "move") => "перенести файл",
            (Self::Russian, "cancel") => "отменить передачу",
            (Self::Russian, _) => "убрать пустые папки",
        }
    }

    pub fn other_there(self, remote: &str) -> String {
        match self {
            Self::English => {
                format!("Something else is at {remote} already. It was left as it is.")
            }
            Self::Russian => {
                format!("По адресу {remote} уже лежит что-то другое. Оно не тронуто.")
            }
        }
    }

    pub fn gone(self, remote: &str) -> String {
        match self {
            Self::English => format!("There is no {remote} on the server."),
            Self::Russian => format!("На сервере нет {remote}."),
        }
    }

    pub fn changed_while_sent(self) -> &'static str {
        match self {
            Self::English => "the file changed while it was being sent",
            Self::Russian => "файл изменился во время отправки",
        }
    }

    pub fn arrived_other(self) -> &'static str {
        match self {
            Self::English => "it did not arrive at its size",
            Self::Russian => "он дошёл не того размера",
        }
    }

    pub fn unknown(self, command: &str) -> String {
        match self {
            Self::English => format!(
                "This storage plugin is asked put, get, list, stat, remove, cancel, move or prune, not {command}."
            ),
            Self::Russian => format!(
                "Этот плагин хранилища отвечает на put, get, list, stat, remove, cancel, move и prune, а не на {command}."
            ),
        }
    }

    pub fn bad_subject(self, field: &str) -> String {
        match self {
            Self::English => format!("kilna sent no {field} for the file."),
            Self::Russian => format!("kilna не передала {field} файла."),
        }
    }

    pub fn sending(self) -> &'static str {
        match self {
            Self::English => "Sending over WebDAV",
            Self::Russian => "Отправка по WebDAV",
        }
    }

    pub fn fetching(self) -> &'static str {
        match self {
            Self::English => "Bringing back over WebDAV",
            Self::Russian => "Возвращение по WebDAV",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_in_russian_is_answered_in_russian_and_any_other_in_english() {
        assert_eq!(Words::of(Some("ru")), Words::Russian);
        assert_eq!(Words::of(Some("es")), Words::English);
        assert_eq!(Words::of(None), Words::English);
    }

    #[test]
    fn everything_left_empty_is_named_in_one_sentence() {
        assert_eq!(
            Words::English.unset(&["address", "password"]),
            "The WebDAV plugin is not set up yet. In its settings, fill in: the address, the app password."
        );
    }
}
