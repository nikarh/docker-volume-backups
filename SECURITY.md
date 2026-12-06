# Security

docker-volume-backups reads every mounted volume, holds the credentials of the backup storage, and on restore writes
into volumes with the capabilities to set ownership. Ways to abuse that are security issues: leaking those credentials
(in logs, archives or error messages), an archive or a storage server that makes a backup, restore or cleanup read,
write or delete anything outside the volumes and the storage it was configured with, or getting more out of the
container than its documented capabilities allow.

Please report them privately, through
[GitHub's vulnerability reporting](https://github.com/nikarh/docker-volume-backups/security/advisories/new), not in a
public issue.
