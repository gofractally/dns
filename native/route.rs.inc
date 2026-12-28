        // This block is installed immediately AFTER the existing x-admin gate.
        if let Some(component) = req_target.strip_prefix(b"/native/admin/apps/".as_slice()) {
            use crate::host_admin;
            let input = match host_admin::validate(req, &req_host, self.peer.secure, component) {
                Ok(input) => input,
                Err((code, why)) => {
                    send(builder.error(code, why));
                    return Ok(());
                }
            };
            if component.is_empty() {
                send(host_admin::list(builder));
                return Ok(());
            }
            let Some(executor) = config.app_executor.get().cloned() else {
                send(builder.error(503, "Node is starting"));
                return Ok(());
            };
            let Some(reply) = self.reply.borrow_mut().take() else { return Ok(()) };
            let redirect = input.is_some() && req.headers.text("sec-fetch-mode") == "navigate";
            let location = req_target.clone();
            let builder = self.builder.clone();
            let usage = self.base.usage();
            let id = node.defer(Box::new(move |answer| {
                let mut response = if redirect && answer.is_ok() {
                    let mut redirect = builder.ok_no_content();
                    redirect.status = 303;
                    redirect.headers.set("Location", location);
                    redirect.headers.set("Cache-Control", "no-store");
                    redirect
                } else {
                    host_admin::answer(&builder, answer)
                };
                response.usage = Charged(usage);
                reply(Outcome::Response(response));
            }));
            if let Err(error) = host_admin::submit(component, input, executor, id) {
                node.finish_deferred(id, Err(error));
            }
            return Ok(());
        }
