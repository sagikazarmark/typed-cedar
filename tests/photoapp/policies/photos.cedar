@id("owner-views")
permit (principal, action == PhotoApp::Action::"viewPhoto", resource)
when { resource.owner == principal };

@id("shared-views")
permit (principal is PhotoApp::User, action in PhotoApp::Action::"readOnly", resource)
when { principal in resource.sharedWith };

@id("group-deletes")
permit (principal in PhotoApp::UserGroup::"7", action == PhotoApp::Action::"deletePhoto", resource);

@id("block-private")
forbid (principal, action, resource is PhotoApp::Photo)
when { resource.private && !(resource.owner == principal) };

@id("edit-mfa")
permit (principal, action == PhotoApp::Action::"editPhoto", resource)
when { context.mfa && resource.owner == principal };

@id("org-creators")
permit (principal in Identity::Org::"acme", action == PhotoApp::Action::"viewPhoto", resource)
when { resource.creator == principal };
