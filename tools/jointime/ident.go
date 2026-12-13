package main

import "github.com/sandertv/gophertunnel/minecraft/protocol/login"

func protocol_identity(name string) login.IdentityData { return login.IdentityData{DisplayName: name} }
